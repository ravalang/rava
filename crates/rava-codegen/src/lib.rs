//! Native LLVM IR emission and create-only executable publication.
#![forbid(unsafe_code)]
use rava_core::{Comparison, Function, Operation, Register, Terminator, Type, VerifiedProgram};
#[cfg(unix)]
mod configured;
mod diagnostics;
#[cfg(unix)]
pub use configured::{
    build_configured, build_configured_test, build_configured_test_artifact,
    build_configured_with_runtime,
};
mod example_evidence;
mod failures;
use failures as failure;
pub use failures::BuildError;
use std::{
    ffi::OsString,
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

fn kind(t: Type) -> u32 {
    t.native_kind()
}

fn operands(args: &[Register], arity: usize) -> String {
    (0..arity)
        .map(|i| {
            args.get(i)
                .map_or_else(|| "i64 0".into(), |r| format!("i64 %r{}", r.0))
        })
        .collect::<Vec<_>>()
        .join(", ")
}
fn signed_compare(c: Comparison) -> &'static str {
    match c {
        Comparison::Equal => "eq",
        Comparison::Unequal => "ne",
        Comparison::Less => "slt",
        Comparison::LessEqual => "sle",
        Comparison::Greater => "sgt",
        Comparison::GreaterEqual => "sge",
    }
}

/// The distinct dispatch functions adapter callbacks use, in first-use order;
/// a callback's trampoline site is its position here.
fn callback_sites(program: &VerifiedProgram) -> Vec<usize> {
    let mut sites = Vec::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Operation::Adapter { callbacks, .. } = &instruction.operation {
                for callback in callbacks {
                    if !sites.contains(&callback.function.0) {
                        sites.push(callback.function.0);
                    }
                }
            }
        }
    }
    sites
}

/// `rava_adapter_trampoline(site, closure)`: the runtime runs a scoped
/// callback through it, with the callback's arguments in
/// `rava_callback_argument` and no runtime borrow held (Design 61 section 5).
fn emit_callback_trampoline(ir: &mut String, program: &VerifiedProgram, arity: usize) {
    let sites = callback_sites(program);
    writeln!(
        ir,
        "define i64 @rava_adapter_trampoline(i32 %site, i64 %closure) uwtable {{\nentry:\n  switch i32 %site, label %invalid ["
    )
    .expect("String write");
    for site in 0..sites.len() {
        writeln!(ir, "    i32 {site}, label %site{site}").expect("String write");
    }
    writeln!(ir, "  ]").expect("String write");
    for (site, function) in sites.iter().enumerate() {
        let dispatch = &program.functions()[*function];
        writeln!(ir, "site{site}:").expect("String write");
        let mut operands = vec!["i64 %closure".to_string()];
        for index in 0..dispatch.parameters.len().saturating_sub(1) {
            writeln!(
                ir,
                "  %site{site}_argument{index} = call i64 @rava_callback_argument(i32 {index})"
            )
            .expect("String write");
            operands.push(format!("i64 %site{site}_argument{index}"));
        }
        while operands.len() < arity {
            operands.push("i64 0".into());
        }
        writeln!(
            ir,
            "  %site{site}_result = call fastcc i64 @rava_fn_{function}({})\n  ret i64 %site{site}_result",
            operands.join(", ")
        )
        .expect("String write");
    }
    writeln!(
        ir,
        "invalid:\n  call void @rava_invalid_function()\n  unreachable\n}}\n"
    )
    .expect("String write");
}

pub fn emit(program: &VerifiedProgram) -> Result<String, BuildError> {
    emit_for_entry(program, None)
}

/// Paired private test artifact. The digest binds the captured input and selected
/// typed assertion; it is checked before the artifact accepts START.
pub fn emit_test(program: &VerifiedProgram, binding_digest: &str) -> Result<String, BuildError> {
    let selected = program
        .selected_test_entry()
        .map_err(BuildError::from_diagnostic)?;
    if !rava_source::identity::valid_digest(binding_digest) {
        use rava_source::diagnostic::{Explanation, FactValue, Reason};
        let span = program.functions()[selected.entry.function.0].span;
        let message = "The test artifact needs a checked input binding.";
        let mut explanation = Explanation::new(Reason::TestEntry);
        explanation.fact(FactValue::Requirement {
            rule: "R068".into(),
            detail: "A prepared test binding is a canonical lowercase SHA-256 digest of the checked input capsule.".into(),
        }, Some(span));
        return Err(BuildError::from_diagnostic(
            rava_source::Diagnostic::at("E_TEST", "R068", message, span).explained(explanation),
        ));
    }
    emit_for_entry(program, Some(binding_digest))
}

fn emit_for_entry(
    program: &VerifiedProgram,
    test_binding: Option<&str>,
) -> Result<String, BuildError> {
    // Design 61: a program that calls adapters needs its composed adapter table.
    program
        .check_adapter_calls()
        .map_err(|error| BuildError::from_diagnostic(error.diagnostic()))?;
    // Bound expansion before allocating native IR for large digit strings.
    let mut estimate = 4096usize;
    let semantic_registration = program
        .semantic_registration()
        .map(|r| r.encode())
        .transpose()
        .map_err(|error| BuildError::from_diagnostic(error.diagnostic()))?;
    if let Some(bytes) = &semantic_registration {
        estimate = estimate.saturating_add(bytes.len().saturating_mul(3) + 512);
    }
    // A program built to run carries its permission description for launchers to read.
    let permissions = if test_binding.is_none() {
        let encoded = rava_compiler::permissions::permission_description(program)
            .map_err(BuildError::from_diagnostic)?
            .encode()
            .into_bytes();
        if encoded.len() > rava_host::policy::MAXIMUM_DESCRIPTION_BYTES {
            let mut explanation = rava_source::diagnostic::Explanation::new(
                rava_source::diagnostic::Reason::BackendLimit,
            );
            explanation.fact(
                rava_source::diagnostic::FactValue::Budget {
                    name: "permission description bytes".into(),
                    maximum: Some(rava_host::policy::MAXIMUM_DESCRIPTION_BYTES as u64),
                    observed: Some(encoded.len() as u64),
                },
                None,
            );
            return Err(BuildError::from_diagnostic(
                rava_source::Diagnostic::error(
                    "E_LIMIT",
                    format!(
                        "The entry's permission description needs {} bytes; its limit is {}.",
                        encoded.len(),
                        rava_host::policy::MAXIMUM_DESCRIPTION_BYTES
                    ),
                )
                .explained(explanation),
            ));
        }
        estimate = estimate.saturating_add(encoded.len().saturating_mul(3) + 512);
        Some(encoded)
    } else {
        None
    };
    for metadata in program.metadata() {
        estimate = estimate.saturating_add(256 + metadata.display_name.len().saturating_mul(128));
    }
    for variant in program.variants() {
        estimate = estimate.saturating_add(512 + variant.name.len() * 128);
        for case in &variant.cases {
            estimate = estimate.saturating_add(256 + case.name.len() * 128);
        }
    }
    for record in program.records() {
        estimate = estimate.saturating_add(512 + record.name.len() * 128);
        for field in &record.fields {
            estimate = estimate.saturating_add(256 + field.name.len() * 128);
        }
    }
    for function in program.functions() {
        estimate = estimate.saturating_add(2048 + function.blocks.len() * 32768);
        for block in &function.blocks {
            estimate = estimate.saturating_add(
                block
                    .parameters
                    .len()
                    .saturating_mul(function.blocks.len())
                    .saturating_mul(40),
            );
            for instruction in &block.instructions {
                let bytes = match &instruction.operation {
                    Operation::ConstructRecord { fields, .. } => 512 + fields.len() * 256,
                    Operation::Call {
                        function,
                        arguments,
                    } if program.closure_construction(*function).is_some() => {
                        2048 + arguments.len() * 256
                    }
                    Operation::String(value) => 512 + value.len() * 128,
                    Operation::Integer { digits, .. } => 512 + digits.len() * 128,
                    Operation::Number {
                        numerator,
                        denominator,
                    } => 2048 + (numerator.len() + denominator.len()) * 128,
                    _ => 4096,
                };
                estimate = estimate.saturating_add(bytes);
            }
        }
    }
    if estimate > 64 * 1024 * 1024 {
        return Err(failure::limit(
            "estimated native IR bytes",
            64 * 1024 * 1024,
            Some(estimate),
            None,
        ));
    }
    let selected = program
        .selected_entry()
        .map_err(BuildError::from_diagnostic)?;
    let entry = selected.function;
    let main = &program.functions()[entry.0];
    let arity = program.maximum_arity();
    let sites = diagnostics::Sites::new(program)?;
    let example_evidence = test_binding
        .map(|binding| {
            example_evidence::bytes(program, binding, semantic_registration.as_ref(), &sites)
        })
        .transpose()?
        .flatten();
    if let Some(bytes) = &example_evidence {
        estimate = estimate.saturating_add(bytes.len().saturating_mul(3) + 512);
        if estimate > 64 * 1024 * 1024 {
            return Err(failure::limit(
                "estimated native IR bytes",
                64 * 1024 * 1024,
                Some(estimate),
                None,
            ));
        }
    }
    let standard_bridge = program.metadata().iter().any(|m| m.role.is_carrier())
        || program
            .functions()
            .iter()
            .flat_map(|f| &f.blocks)
            .flat_map(|b| &b.instructions)
            .any(|instruction| {
                matches!(&instruction.operation, Operation::Collection { operation, .. }
            if (117..=235).contains(&(*operation as u32)))
            });
    let mut ir = String::from(
        "; Rava native ABI 1\nsource_filename = \"rava\"\n\ndeclare void @rava_init()\ndeclare void @rava_frame_enter()\ndeclare i64 @rava_frame_leave(i64, i32)\ndeclare i64 @rava_scope_renew(i64, i32)\ndeclare void @rava_tail_begin()\ndeclare void @rava_tail_keep(i64)\ndeclare void @rava_tail_exit()\ndeclare i64 @rava_int_new()\ndeclare void @rava_int_seal(i64)\ndeclare i64 @rava_int_digit(i64, i32, i32)\ndeclare i64 @rava_int_negate(i64)\ndeclare i64 @rava_int_add(i64, i64)\ndeclare i64 @rava_int_subtract(i64, i64)\ndeclare i64 @rava_int_multiply(i64, i64)\ndeclare i32 @rava_int_compare(i64, i64)\ndeclare i64 @rava_number_new(i64, i64)\ndeclare i64 @rava_number_from_int(i64)\ndeclare i64 @rava_number_negate(i64)\ndeclare i64 @rava_number_add(i64, i64)\ndeclare i64 @rava_number_subtract(i64, i64)\ndeclare i64 @rava_number_multiply(i64, i64)\ndeclare i32 @rava_number_compare(i64, i64)\ndeclare i64 @rava_string_new()\ndeclare void @rava_string_push(i64, i32)\ndeclare i64 @rava_string_seal(i64)\ndeclare i64 @rava_string_concatenate(i64, i64)\ndeclare i32 @rava_string_compare(i64, i64)\ndeclare i32 @rava_finish(i64, i32)\n\n",
    );
    if let Some(bytes) = &semantic_registration {
        writeln!(
            ir,
            "declare void @{}()\ndeclare void @rava_semantics_register_v1(ptr, i64)",
            rava_core::concepts::registration::SYMBOL
        )
        .expect("String write");
        let escaped = bytes
            .iter()
            .map(|byte| format!("\\{byte:02X}"))
            .collect::<String>();
        writeln!(
            ir,
            "@rava_semantics = private constant [{} x i8] c\"{}\"",
            bytes.len(),
            escaped
        )
        .expect("String write");
    }
    ir.push_str("declare void @rava_record_schema_begin(i32, i32)\ndeclare void @rava_record_schema_name(i32, i32, i32)\ndeclare void @rava_record_schema_field(i32, i32, i32)\ndeclare void @rava_record_schemas_seal()\ndeclare i64 @rava_record_new(i32)\ndeclare void @rava_record_set(i64, i32, i64, i32)\ndeclare i64 @rava_record_seal(i64)\ndeclare i64 @rava_record_get(i64, i32, i32, i32)\ndeclare i64 @rava_record_equal(i64, i64)\n\n");
    ir.push_str("declare void @rava_variant_schema_begin(i32, i32)\ndeclare void @rava_variant_schema_name(i32, i32, i32)\ndeclare void @rava_variant_schema_case(i32, i32, i32)\ndeclare i64 @rava_variant_new(i32, i32, i64, i32)\ndeclare i64 @rava_variant_is(i64, i32, i32)\ndeclare i64 @rava_variant_payload(i64, i32, i32, i32)\ndeclare i32 @rava_variant_compare(i64, i64)\n");
    ir.push_str("declare void @rava_semantic_work_begin_v1()\ndeclare void @rava_semantic_work_tick_v1()\ndeclare void @rava_semantic_work_end_v1()\n");
    ir.push_str("declare i64 @rava_collection(i32, i64, i32, i64, i32, i64, i32, i64, i32, i32)\n");
    ir.push_str("declare i64 @rava_collection5(i32, i64, i32, i64, i32, i64, i32, i64, i32, i64, i32, i32)\n");
    ir.push_str("declare void @rava_type_nominal(i32, ptr, i64)\ndeclare void @rava_type_form(i32, ptr, i64, i32)\ndeclare void @rava_type_rule(ptr, i64)\ndeclare void @rava_type_role(i32, i32)\ndeclare void @rava_type_label(i32, i32)\ndeclare i64 @rava_exact_divide(i64, i64, i32)\ndeclare void @rava_invalid_function() noreturn\n");
    ir.push_str("declare void @rava_task_poll()\ndeclare void @rava_task_stack_check(i64)\ndeclare i64 @rava_tasks(ptr, i64, i32, i64, i32, i64, i32, i32, i32, i32)\n");
    for metadata in program.metadata() {
        if let Some(nominal) = &metadata.nominal {
            let bytes = serde_json::to_vec(nominal).expect("verified nominal identity");
            let escaped = bytes
                .iter()
                .map(|byte| format!("\\{byte:02X}"))
                .collect::<String>();
            writeln!(
                ir,
                "@rava_nominal_{} = private constant [{} x i8] c\"{}\"",
                metadata.ty.native_kind(),
                bytes.len(),
                escaped
            )
            .expect("String write");
        }
    }
    for metadata in program.metadata() {
        if let Some(form) = &metadata.form {
            let bytes = serde_json::to_vec(form).expect("verified type form");
            let escaped = bytes
                .iter()
                .map(|byte| format!("\\{byte:02X}"))
                .collect::<String>();
            writeln!(
                ir,
                "@rava_type_form_{} = private constant [{} x i8] c\"{}\"",
                metadata.ty.native_kind(),
                bytes.len(),
                escaped
            )
            .expect("String write");
        }
    }
    for (index, rule) in program.rules().iter().enumerate() {
        let bytes = serde_json::to_vec(rule).expect("verified rule metadata");
        let escaped = bytes
            .iter()
            .map(|byte| format!("\\{byte:02X}"))
            .collect::<String>();
        writeln!(
            ir,
            "@rava_rule_{index} = private constant [{} x i8] c\"{escaped}\"",
            bytes.len()
        )
        .expect("String write");
    }
    sites.emit_table(&mut ir);
    if let Some(bytes) = &permissions {
        let escaped = bytes
            .iter()
            .map(|byte| format!("\\{byte:02X}"))
            .collect::<String>();
        let section = if cfg!(target_os = "macos") {
            format!(
                "{},{}",
                rava_host::policy::MACHO_SEGMENT,
                rava_host::policy::MACHO_SECTION
            )
        } else {
            rava_host::policy::ELF_SECTION.to_owned()
        };
        writeln!(
            ir,
            "@rava_permissions = private constant [{} x i8] c\"{escaped}\", section \"{section}\", align 1\n@llvm.used = appending global [1 x ptr] [ptr @rava_permissions], section \"llvm.metadata\"",
            bytes.len()
        )
        .expect("String write");
    }
    if let Some(binding) = test_binding {
        writeln!(ir, "@rava_test_binding = private constant [64 x i8] c\"{binding}\"\ndeclare i32 @rava_test_prepare(ptr, i64)\ndeclare void @rava_test_host()\ndeclare i32 @rava_test_execute(ptr, i32, i32)").expect("String write");
    }
    if let Some(bytes) = &example_evidence {
        example_evidence::emit_constant(bytes, &mut ir);
    }
    if standard_bridge {
        writeln!(ir, "declare void @{}()", rava_stdlib::BRIDGE_SYMBOL).expect("String write");
    }
    if let Some(table) = program.adapters() {
        writeln!(
            ir,
            "declare void @{}()\ndeclare void @rava_adapter_begin(i32, i32, i32)\ndeclare void @rava_adapter_argument(i64, i32)\ndeclare void @rava_adapter_callback(i64, i32, i32, i32)\ndeclare void @rava_adapter_callback_parameter(i32)\ndeclare i64 @rava_adapter_end(i32)\ndeclare void @rava_adapter_callbacks(ptr)\ndeclare i64 @rava_callback_argument(i32)",
            table.guard()
        )
        .expect("String write");
        emit_callback_trampoline(&mut ir, program, arity);
    }
    let task_dispatchers = program
        .functions()
        .iter()
        .flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions)
        .filter_map(|i| match &i.operation {
            Operation::Tasks { function, .. } => Some(function.0),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    for dispatcher in task_dispatchers {
        let args = (0..arity)
            .map(|i| if i == 0 { "i64 %closure" } else { "i64 0" })
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            ir,
            "define i64 @rava_task_wrapper_{dispatcher}(i64 %closure) uwtable {{\nentry:"
        )
        .expect("String write");
        diagnostics::set(&mut ir, sites.functions[dispatcher].entry);
        writeln!(ir,"  call void @rava_task_stack_check(i64 {})\n  %result = call fastcc i64 @rava_fn_{dispatcher}({args})\n  ret i64 %result\n}}\n",task_frame_allowance(&program.functions()[dispatcher],arity)).expect("String write");
    }
    // Each `run workers` dispatcher takes a plan's work closure and its Ports.
    let http_dispatchers = program
        .functions()
        .iter()
        .flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions)
        .filter_map(|i| match &i.operation {
            Operation::HttpServe { function, .. } => Some(function.0),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    if !http_dispatchers.is_empty() {
        ir.push_str("declare i64 @rava_serve_http(ptr, i64, i32, i64, i32, i64, i32, i32, i32, i32, i32, i32, i32)\n");
    }
    for dispatcher in http_dispatchers {
        let args = (0..arity)
            .map(|i| match i {
                0 => "i64 %closure",
                1 => "i64 %request",
                2 => "i64 %context",
                _ => "i64 0",
            })
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            ir,
            "define i64 @rava_http_wrapper_{dispatcher}(i64 %closure, i64 %request, i64 %context) uwtable {{\nentry:"
        )
        .expect("String write");
        diagnostics::set(&mut ir, sites.functions[dispatcher].entry);
        writeln!(ir,"  call void @rava_task_stack_check(i64 {})\n  %result = call fastcc i64 @rava_fn_{dispatcher}({args})\n  ret i64 %result\n}}\n",task_frame_allowance(&program.functions()[dispatcher],arity)).expect("String write");
    }
    let worker_dispatchers = program
        .functions()
        .iter()
        .flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions)
        .filter_map(|i| match &i.operation {
            Operation::Workers { function, .. } => Some(function.0),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    if !worker_dispatchers.is_empty() {
        ir.push_str("declare i64 @rava_workers(ptr, i64, i32, i64, i32, i64, i32, i64, i32, i64, i32, i32, i32, i32, i32)\n");
    }
    for dispatcher in worker_dispatchers {
        let args = (0..arity)
            .map(|i| match i {
                0 => "i64 %closure",
                1 => "i64 %ports",
                _ => "i64 0",
            })
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            ir,
            "define i64 @rava_worker_wrapper_{dispatcher}(i64 %closure, i64 %ports) uwtable {{\nentry:"
        )
        .expect("String write");
        diagnostics::set(&mut ir, sites.functions[dispatcher].entry);
        writeln!(ir,"  call void @rava_task_stack_check(i64 {})\n  %result = call fastcc i64 @rava_fn_{dispatcher}({args})\n  ret i64 %result\n}}\n",task_frame_allowance(&program.functions()[dispatcher],arity)).expect("String write");
    }
    for (index, f) in program.functions().iter().enumerate() {
        emit_function(&mut ir, index, f, program, arity, &sites.functions[index]);
    }
    let zero_args = (0..arity)
        .map(|i| {
            if i < main.parameters.len() {
                format!("i64 %grant{i}")
            } else {
                "i64 0".into()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    ir.push_str("declare void @rava_effect_enter(i32)\ndeclare void @rava_effect_exit()\ndeclare void @rava_live_enter()\ndeclare void @rava_live_set(i32,i64,i32)\ndeclare void @rava_live_exit()\n");
    ir.push_str("declare void @rava_launch_parameter(i32)\ndeclare void @rava_launch_label(i32)\ndeclare void @rava_launch()\ndeclare i64 @rava_launch_get(i32)\n");
    // A language 0.0.2 or later program declares its profile before launch, so the
    // launch installs the I/O and work policy; 0.1 programs are emitted unchanged.
    let mut profile = String::new();
    if program.profile() >= rava_core::LanguageProfile::V0_2 {
        let number = if program.profile() == rava_core::LanguageProfile::V0_2 {
            2
        } else {
            3
        };
        ir.push_str("declare void @rava_language_profile_v1(i32)\n");
        profile.push_str(&format!(
            "  call void @rava_language_profile_v1(i32 {number})\n"
        ));
    }
    // A program using the I/O test registration's operations declares it, so
    // its launch installs the registration (Design 112, increment 5).
    if program.test_registration() {
        ir.push_str("declare void @rava_test_registration_v1()\n");
        profile.push_str("  call void @rava_test_registration_v1()\n");
    }
    if test_binding.is_some() {
        write!(ir, "define i64 @rava_test_body() uwtable {{\nentry:\n  call void @rava_init()\n{profile}  call void @rava_test_host()\n").expect("String write");
    } else {
        writeln!(ir, "define i32 @main() {{\nentry:\n  call void @rava_diagnostics_register_v1(ptr @rava_diagnostic_table, i64 {})\n  call void @rava_init()", sites.bytes.len()).expect("String write");
        ir.push_str(&profile);
    }
    if semantic_registration.is_some() {
        writeln!(
            ir,
            "  call void @{}()",
            rava_core::concepts::registration::SYMBOL
        )
        .expect("String write");
    }
    if standard_bridge {
        writeln!(ir, "  call void @{}()", rava_stdlib::BRIDGE_SYMBOL).expect("String write");
    }
    // Design 61: the exact adapter-set guard runs before module initialization,
    // then the program's callback trampoline is registered.
    if let Some(table) = program.adapters() {
        writeln!(
            ir,
            "  call void @{}()\n  call void @rava_adapter_callbacks(ptr @rava_adapter_trampoline)",
            table.guard()
        )
        .expect("String write");
    }
    for (index, record) in program.records().iter().enumerate() {
        let kind = Type::Record(rava_core::RecordId(index)).native_kind();
        writeln!(
            ir,
            "  call void @rava_record_schema_begin(i32 {kind}, i32 {})",
            record.fields.len()
        )
        .expect("String write");
        for ch in record.name.bytes() {
            writeln!(
                ir,
                "  call void @rava_record_schema_name(i32 {kind}, i32 -1, i32 {ch})"
            )
            .expect("String write");
        }
        for (field, info) in record.fields.iter().enumerate() {
            writeln!(
                ir,
                "  call void @rava_record_schema_field(i32 {kind}, i32 {field}, i32 {})",
                info.ty.native_kind()
            )
            .expect("String write");
            for ch in info.name.bytes() {
                writeln!(
                    ir,
                    "  call void @rava_record_schema_name(i32 {kind}, i32 {field}, i32 {ch})"
                )
                .expect("String write");
            }
        }
    }
    for (index, variant) in program.variants().iter().enumerate() {
        let kind = Type::Variant(rava_core::VariantId(index)).native_kind();
        writeln!(
            ir,
            "  call void @rava_variant_schema_begin(i32 {kind}, i32 {})",
            variant.cases.len()
        )
        .expect("String write");
        for ch in variant.name.bytes() {
            writeln!(
                ir,
                "  call void @rava_variant_schema_name(i32 {kind}, i32 -1, i32 {ch})"
            )
            .expect("String write");
        }
        for (case, info) in variant.cases.iter().enumerate() {
            writeln!(
                ir,
                "  call void @rava_variant_schema_case(i32 {kind}, i32 {case}, i32 {})",
                info.payload.map_or(5, Type::native_kind)
            )
            .expect("String write");
            for ch in info.name.bytes() {
                writeln!(
                    ir,
                    "  call void @rava_variant_schema_name(i32 {kind}, i32 {case}, i32 {ch})"
                )
                .expect("String write");
            }
        }
    }
    for metadata in program.metadata() {
        let kind = metadata.ty.native_kind();
        writeln!(
            ir,
            "  call void @rava_type_role(i32 {kind}, i32 {})",
            metadata.role as u32
        )
        .expect("String write");
        if let Some(nominal) = &metadata.nominal {
            let bytes = serde_json::to_vec(nominal).expect("verified nominal identity");
            writeln!(
                ir,
                "  call void @rava_type_nominal(i32 {kind}, ptr @rava_nominal_{kind}, i64 {})",
                bytes.len()
            )
            .expect("String write");
        }
        if let Some(form) = &metadata.form {
            let length = form.encoded_len(65_536).expect("verified type form");
            let visibility = metadata
                .rule_public
                .map_or(0, |public| if public { 2 } else { 1 });
            writeln!(
                ir,
                "  call void @rava_type_form(i32 {kind}, ptr @rava_type_form_{kind}, i64 {length}, i32 {visibility})"
            )
            .expect("String write");
        }
        for scalar in metadata.display_name.chars() {
            writeln!(
                ir,
                "  call void @rava_type_label(i32 {kind}, i32 {})",
                scalar as u32
            )
            .expect("String write");
        }
    }
    for (index, rule) in program.rules().iter().enumerate() {
        let length = rule.encoded_len(65_536).expect("verified rule metadata");
        writeln!(
            ir,
            "  call void @rava_type_rule(ptr @rava_rule_{index}, i64 {length})"
        )
        .expect("String write");
    }
    if let Some(bytes) = &semantic_registration {
        writeln!(
            ir,
            "  call void @rava_semantics_register_v1(ptr @rava_semantics, i64 {})",
            bytes.len()
        )
        .expect("String write");
    }
    writeln!(ir, "  call void @rava_record_schemas_seal()").expect("String write");
    for p in &main.parameters {
        writeln!(ir, "  call void @rava_launch_parameter(i32 {})", kind(p.ty))
            .expect("String write");
        for c in p.label.chars() {
            writeln!(ir, "  call void @rava_launch_label(i32 {})", c as u32).expect("String write");
        }
    }
    writeln!(ir, "  call void @rava_launch()").expect("String write");
    for i in 0..main.parameters.len() {
        writeln!(ir, "  %grant{i} = call i64 @rava_launch_get(i32 {i})").expect("String write");
    }
    writeln!(
        ir,
        "  %value = call fastcc i64 @rava_fn_{}({zero_args})",
        entry.0
    )
    .expect("String write");
    diagnostics::set(&mut ir, sites.functions[entry.0].entry);
    if test_binding.is_some() {
        let assertion = match program
            .selected_test_entry()
            .map_err(BuildError::from_diagnostic)?
            .assertion
        {
            rava_core::entry::Assertion::Bool => 0,
            rava_core::entry::Assertion::Rule => 1,
            rava_core::entry::Assertion::Assessment => 2,
        };
        ir.push_str("  ret i64 %value\n}\n");
        writeln!(ir, "define i32 @main() uwtable {{\nentry:\n  call void @rava_diagnostics_register_v1(ptr @rava_diagnostic_table, i64 {})", sites.bytes.len()).expect("String write");
        if let Some(bytes) = &example_evidence {
            writeln!(ir, "  %prepared = call i32 @rava_test_prepare_example_v1(ptr @rava_test_binding, i64 64, ptr @rava_test_example_evidence, i64 {})", bytes.len()).expect("String write");
        } else {
            ir.push_str(
                "  %prepared = call i32 @rava_test_prepare(ptr @rava_test_binding, i64 64)\n",
            );
        }
        writeln!(ir, "  %ready = icmp eq i32 %prepared, 0\n  br i1 %ready, label %execute, label %stop\nexecute:\n  %status = call i32 @rava_test_execute(ptr @rava_test_body, i32 {}, i32 {assertion})\n  ret i32 %status\nstop:\n  ret i32 %prepared\n}}", kind(main.result_type)).expect("String write");
    } else {
        writeln!(
            ir,
            "  %status = call i32 @rava_finish(i64 %value, i32 {})\n  ret i32 %status\n}}",
            kind(main.result_type)
        )
        .expect("String write");
    }
    Ok(ir)
}
// Bound LLVM's per-basic-block instruction selection work for generated sources.
const BLOCK_CHUNK: usize = 128;
fn exit_label(block: usize, instructions: usize) -> String {
    let part = instructions.saturating_sub(1) / BLOCK_CHUNK;
    if part == 0 {
        format!("b{block}")
    } else {
        format!("b{block}_part{part}")
    }
}
fn emit_function(
    ir: &mut String,
    index: usize,
    f: &Function,
    program: &VerifiedProgram,
    arity: usize,
    sites: &diagnostics::FunctionSites,
) {
    let params = (0..arity)
        .map(|i| {
            if i < f.parameters.len() {
                format!("i64 %r{}", f.parameters[i].register.0)
            } else {
                format!("i64 %pad{i}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        ir,
        "define fastcc i64 @rava_fn_{index}({params}) uwtable {{"
    )
    .expect("String write");
    let depths = rava_core::allocation_depths(f).expect("verified allocation scopes");
    for (block_id, block) in f.blocks.iter().enumerate() {
        let mut depth = depths[block_id];
        writeln!(ir, "b{block_id}:").expect("String write");
        for (position, register) in block.parameters.iter().enumerate() {
            let incoming = f
                .blocks
                .iter()
                .enumerate()
                .filter_map(|(from, b)| match &b.terminator {
                    Terminator::Jump { target, arguments } if target.0 == block_id => {
                        Some(format!(
                            "[ %r{}, %{} ]",
                            arguments[position].0,
                            exit_label(from, b.instructions.len())
                        ))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(ir, "  %r{} = phi i64 {incoming}", register.0).expect("String write");
        }
        diagnostics::set(
            ir,
            if block_id == 0 {
                sites.entry
            } else {
                sites.blocks[block_id].entry
            },
        );
        writeln!(ir, "  call void @rava_task_poll()").expect("String write");
        if block_id == 0 {
            writeln!(
                ir,
                "  call void @rava_frame_enter()\n  call void @rava_live_enter()"
            )
            .expect("String write");
            writeln!(ir, "  call void @rava_effect_enter(i32 {})", f.effects)
                .expect("String write");
            for p in &f.parameters {
                writeln!(
                    ir,
                    "  call void @rava_live_set(i32 {}, i64 %r{}, i32 {})",
                    p.register.0,
                    p.register.0,
                    kind(p.ty)
                )
                .expect("String write");
            }
        }
        for register in &block.parameters {
            writeln!(
                ir,
                "  call void @rava_live_set(i32 {}, i64 %r{}, i32 {})",
                register.0,
                register.0,
                kind(f.registers[register.0].ty)
            )
            .expect("String write");
        }
        for (instruction_index, instruction) in block.instructions.iter().enumerate() {
            if instruction_index > 0 && instruction_index % BLOCK_CHUNK == 0 {
                let label = format!("b{block_id}_part{}", instruction_index / BLOCK_CHUNK);
                writeln!(ir, "  br label %{label}\n{label}:").expect("String write");
            }
            let site = sites.blocks[block_id].instructions[instruction_index];
            diagnostics::set(ir, site);
            let r = instruction.destination.0;
            match &instruction.operation {
                Operation::Collection {
                    operation,
                    arguments,
                } => {
                    let mut args = vec![format!("i32 {}", *operation as u32)];
                    let (entry, slots) = if arguments.len() == 5 {
                        ("rava_collection5", 5)
                    } else {
                        ("rava_collection", 4)
                    };
                    for i in 0..slots {
                        if let Some(value) = arguments.get(i) {
                            args.push(format!(
                                "i64 %r{}, i32 {}",
                                value.0,
                                kind(f.registers[value.0].ty)
                            ));
                        } else {
                            args.push("i64 0, i32 2".into());
                        }
                    }
                    args.push(format!("i32 {}", kind(f.registers[r].ty)));
                    writeln!(ir, "  %r{r} = call i64 @{entry}({})", args.join(", "))
                        .expect("String write");
                }
                Operation::Adapter {
                    adapter,
                    operation,
                    arguments,
                    callbacks,
                } => {
                    writeln!(
                        ir,
                        "  call void @rava_adapter_begin(i32 {adapter}, i32 {operation}, i32 {})",
                        arguments.len()
                    )
                    .expect("String write");
                    let sites = callback_sites(program);
                    for (index, value) in arguments.iter().enumerate() {
                        let argument_kind = kind(f.registers[value.0].ty);
                        match callbacks.iter().find(|c| c.argument as usize == index) {
                            None => writeln!(
                                ir,
                                "  call void @rava_adapter_argument(i64 %r{}, i32 {argument_kind})",
                                value.0
                            )
                            .expect("String write"),
                            Some(callback) => {
                                let dispatch = &program.functions()[callback.function.0];
                                let site = sites
                                    .iter()
                                    .position(|function| *function == callback.function.0)
                                    .expect("callback site");
                                writeln!(
                                    ir,
                                    "  call void @rava_adapter_callback(i64 %r{}, i32 {argument_kind}, i32 {site}, i32 {})",
                                    value.0,
                                    kind(dispatch.result_type)
                                )
                                .expect("String write");
                                for parameter in dispatch.parameters.iter().skip(1) {
                                    writeln!(
                                        ir,
                                        "  call void @rava_adapter_callback_parameter(i32 {})",
                                        kind(parameter.ty)
                                    )
                                    .expect("String write");
                                }
                            }
                        }
                    }
                    writeln!(
                        ir,
                        "  %r{r} = call i64 @rava_adapter_end(i32 {})",
                        kind(f.registers[r].ty)
                    )
                    .expect("String write");
                }
                Operation::ConstructVariant {
                    variant,
                    case,
                    payload,
                } => {
                    let payload_kind = program.variants()[variant.0].cases[*case]
                        .payload
                        .map_or(5, Type::native_kind);
                    let value = payload.map_or_else(|| "0".into(), |v| format!("%r{}", v.0));
                    writeln!(ir, "  %r{r} = call i64 @rava_variant_new(i32 {}, i32 {case}, i64 {value}, i32 {payload_kind})", kind(Type::Variant(*variant))).expect("String write");
                }
                Operation::IsCase {
                    value,
                    variant,
                    case,
                } => {
                    writeln!(
                        ir,
                        "  %r{r} = call i64 @rava_variant_is(i64 %r{}, i32 {}, i32 {case})",
                        value.0,
                        kind(Type::Variant(*variant))
                    )
                    .expect("String write");
                }
                Operation::VariantPayload {
                    value,
                    variant,
                    case,
                } => {
                    writeln!(ir, "  %r{r} = call i64 @rava_variant_payload(i64 %r{}, i32 {}, i32 {case}, i32 {})", value.0, kind(Type::Variant(*variant)), kind(f.registers[r].ty)).expect("String write");
                }

                Operation::ConstructRecord { record, fields } => {
                    let layout = &program.records()[record.0];
                    writeln!(
                        ir,
                        "  %record{r} = call i64 @rava_record_new(i32 {})",
                        kind(Type::Record(*record))
                    )
                    .expect("String write");
                    for (index, (value, field)) in fields.iter().zip(&layout.fields).enumerate() {
                        writeln!(ir,"  call void @rava_record_set(i64 %record{r}, i32 {index}, i64 %r{}, i32 {})",value.0,kind(field.ty)).expect("String write");
                    }
                    writeln!(ir, "  %r{r} = call i64 @rava_record_seal(i64 %record{r})")
                        .expect("String write");
                }
                Operation::ProjectField {
                    value,
                    record,
                    field,
                } => {
                    writeln!(ir,"  %r{r} = call i64 @rava_record_get(i64 %r{}, i32 {}, i32 {field}, i32 {})",value.0,kind(Type::Record(*record)),kind(f.registers[r].ty)).expect("String write");
                }
                Operation::BeginScope => {
                    writeln!(
                        ir,
                        "  call void @rava_frame_enter()\n  %r{r} = add i64 0, 0"
                    )
                    .expect("String write");
                    depth += 1;
                }
                Operation::RenewScope(value) => {
                    writeln!(
                        ir,
                        "  %r{r} = call i64 @rava_scope_renew(i64 %r{}, i32 {})",
                        value.0,
                        kind(f.registers[value.0].ty)
                    )
                    .expect("String write");
                }
                Operation::EndScope(value) => {
                    writeln!(
                        ir,
                        "  %r{r} = call i64 @rava_frame_leave(i64 %r{}, i32 {})",
                        value.0,
                        kind(f.registers[value.0].ty)
                    )
                    .expect("String write");
                    depth -= 1;
                }
                Operation::String(value) => {
                    writeln!(ir, "  %string{r} = call i64 @rava_string_new()")
                        .expect("String write");
                    for ch in value.chars() {
                        writeln!(
                            ir,
                            "  call void @rava_string_push(i64 %string{r}, i32 {})",
                            ch as u32
                        )
                        .expect("String write");
                    }
                    writeln!(ir, "  %r{r} = call i64 @rava_string_seal(i64 %string{r})")
                        .expect("String write");
                }
                Operation::Concatenate(a, b) => {
                    writeln!(
                        ir,
                        "  %r{r} = call i64 @rava_string_concatenate(i64 %r{}, i64 %r{})",
                        a.0, b.0
                    )
                    .expect("String write");
                }
                Operation::Integer { radix, digits } => {
                    writeln!(ir, "  %lit{r}_0 = call i64 @rava_int_new()").expect("String write");
                    for (position, digit) in digits.chars().enumerate() {
                        let destination = if position + 1 == digits.len() {
                            format!("r{r}")
                        } else {
                            format!("lit{r}_{}", position + 1)
                        };
                        let digit = digit.to_digit(*radix).expect("verified integer digit");
                        writeln!(ir,"  %{destination} = call i64 @rava_int_digit(i64 %lit{r}_{position}, i32 {radix}, i32 {digit})").expect("String write");
                    }
                    writeln!(ir, "  call void @rava_int_seal(i64 %r{r})").expect("String write");
                }
                Operation::Number {
                    numerator,
                    denominator,
                } => {
                    for (name, digits) in [("num", numerator), ("den", denominator)] {
                        writeln!(ir, "  %{name}{r}_0 = call i64 @rava_int_new()")
                            .expect("String write");
                        for (position, digit) in digits.chars().enumerate() {
                            let destination = if position + 1 == digits.len() {
                                format!("{name}{r}")
                            } else {
                                format!("{name}{r}_{}", position + 1)
                            };
                            let digit = digit.to_digit(10).expect("verified decimal digit");
                            writeln!(ir, "  %{destination} = call i64 @rava_int_digit(i64 %{name}{r}_{position}, i32 10, i32 {digit})").expect("String write");
                        }
                        writeln!(ir, "  call void @rava_int_seal(i64 %{name}{r})")
                            .expect("String write");
                    }
                    writeln!(
                        ir,
                        "  %r{r} = call i64 @rava_number_new(i64 %num{r}, i64 %den{r})"
                    )
                    .expect("String write");
                }
                Operation::AsNumber(a) => {
                    writeln!(
                        ir,
                        "  %r{r} = call i64 @rava_number_from_int(i64 %r{})",
                        a.0
                    )
                    .expect("String write");
                }
                Operation::Bool(v) => {
                    writeln!(ir, "  %r{r} = add i64 0, {}", u8::from(*v)).expect("String write");
                }
                Operation::Unit => {
                    writeln!(ir, "  %r{r} = add i64 0, 0").expect("String write");
                }
                Operation::Negate(a) => {
                    let family = if f.registers[a.0].ty == Type::Number {
                        "number"
                    } else {
                        "int"
                    };
                    writeln!(
                        ir,
                        "  %r{r} = call i64 @rava_{family}_negate(i64 %r{})",
                        a.0
                    )
                    .expect("String write");
                }
                Operation::Not(a) => {
                    writeln!(ir, "  %r{r} = xor i64 %r{}, 1", a.0).expect("String write");
                }
                Operation::Divide(a, b) => {
                    writeln!(
                        ir,
                        "  %r{r} = call i64 @rava_exact_divide(i64 %r{}, i64 %r{}, i32 {})",
                        a.0,
                        b.0,
                        kind(f.registers[a.0].ty)
                    )
                    .expect("String write");
                }
                Operation::Add(a, b) | Operation::Subtract(a, b) | Operation::Multiply(a, b) => {
                    let family = if f.registers[a.0].ty == Type::Number {
                        "number"
                    } else {
                        "int"
                    };
                    let name = match instruction.operation {
                        Operation::Add(..) => "add",
                        Operation::Subtract(..) => "subtract",
                        _ => "multiply",
                    };
                    writeln!(
                        ir,
                        "  %r{r} = call i64 @rava_{family}_{name}(i64 %r{}, i64 %r{})",
                        a.0, b.0
                    )
                    .expect("String write");
                }
                Operation::Compare(comparison, a, b)
                    if matches!(f.registers[a.0].ty, Type::Record(_) | Type::Variant(_))
                        && matches!(comparison, Comparison::Equal | Comparison::Unequal) =>
                {
                    writeln!(
                        ir,
                        "  %equal{r} = call i64 @rava_record_equal(i64 %r{}, i64 %r{})",
                        a.0, b.0
                    )
                    .expect("String write");
                    writeln!(
                        ir,
                        "  %r{r} = xor i64 %equal{r}, {}",
                        u8::from(*comparison == Comparison::Unequal)
                    )
                    .expect("String write");
                }
                Operation::Compare(comparison, a, b)
                    if matches!(f.registers[a.0].ty, Type::Variant(_)) =>
                {
                    let predicate = signed_compare(*comparison);
                    writeln!(ir, "  %order{r} = call i32 @rava_variant_compare(i64 %r{}, i64 %r{})\n  %test{r} = icmp {predicate} i32 %order{r}, 0\n  %r{r} = zext i1 %test{r} to i64", a.0, b.0).expect("String write");
                }
                Operation::Compare(comparison, a, b) => {
                    let predicate = signed_compare(*comparison);
                    if matches!(f.registers[a.0].ty, Type::Int | Type::Number | Type::String) {
                        let family = match f.registers[a.0].ty {
                            Type::Number => "number",
                            Type::String => "string",
                            _ => "int",
                        };
                        writeln!(ir,"  %order{r} = call i32 @rava_{family}_compare(i64 %r{}, i64 %r{})\n  %test{r} = icmp {predicate} i32 %order{r}, 0",a.0,b.0).expect("String write");
                    } else {
                        writeln!(ir, "  %test{r} = icmp {predicate} i64 %r{}, %r{}", a.0, b.0)
                            .expect("String write");
                    }
                    writeln!(ir, "  %r{r} = zext i1 %test{r} to i64").expect("String write");
                }
                Operation::BeginSemanticWork
                | Operation::SemanticWorkTick
                | Operation::EndSemanticWork => {
                    let function = match &instruction.operation {
                        Operation::BeginSemanticWork => "rava_semantic_work_begin_v1",
                        Operation::SemanticWorkTick => "rava_semantic_work_tick_v1",
                        Operation::EndSemanticWork => "rava_semantic_work_end_v1",
                        _ => unreachable!(),
                    };
                    writeln!(ir, "  call void @{function}()\n  %r{r} = add i64 0, 0")
                        .expect("String write");
                }
                Operation::Tasks {
                    function,
                    arguments,
                    until_imperfect,
                } => {
                    let values = arguments
                        .iter()
                        .map(|a| format!("i64 %r{}, i32 {}", a.0, kind(f.registers[a.0].ty)))
                        .collect::<Vec<_>>()
                        .join(", ");
                    writeln!(ir,"  %r{r} = call i64 @rava_tasks(ptr @rava_task_wrapper_{}, {values}, i32 {}, i32 {}, i32 {})",function.0,kind(f.registers[r].ty),kind(program.functions()[function.0].result_type),u32::from(*until_imperfect)).expect("String write");
                }
                Operation::HttpServe {
                    function,
                    arguments,
                } => {
                    let values = arguments
                        .iter()
                        .map(|a| format!("i64 %r{}, i32 {}", a.0, kind(f.registers[a.0].ty)))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let callee = &program.functions()[function.0];
                    writeln!(ir,"  %r{r} = call i64 @rava_serve_http(ptr @rava_http_wrapper_{}, {values}, i32 {}, i32 {}, i32 {}, i32 {}, i32 {}, i32 {})",function.0,kind(f.registers[r].ty),kind(callee.parameters[0].ty),kind(callee.parameters[1].ty),kind(callee.parameters[2].ty),kind(callee.result_type),u32::from(callee.effects)).expect("String write");
                }
                Operation::Workers {
                    function,
                    arguments,
                } => {
                    let values = arguments
                        .iter()
                        .map(|a| format!("i64 %r{}, i32 {}", a.0, kind(f.registers[a.0].ty)))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let callee = &program.functions()[function.0];
                    writeln!(ir,"  %r{r} = call i64 @rava_workers(ptr @rava_worker_wrapper_{}, {values}, i32 {}, i32 {}, i32 {}, i32 {})",function.0,kind(f.registers[r].ty),kind(callee.parameters[0].ty),kind(callee.parameters[1].ty),kind(callee.result_type)).expect("String write");
                }
                Operation::Call {
                    function,
                    arguments,
                } => {
                    if let Some(construction) = program.closure_construction(*function) {
                        let (payload, payload_kind) = if let Some(record) = construction.environment
                        {
                            let layout = &program.records()[record.0];
                            let environment_kind = kind(Type::Record(record));
                            writeln!(ir, "  %closure_env{r} = call i64 @rava_record_new(i32 {environment_kind})").expect("String write");
                            for (index, (value, field)) in
                                arguments.iter().zip(&layout.fields).enumerate()
                            {
                                writeln!(ir,"  call void @rava_record_set(i64 %closure_env{r}, i32 {index}, i64 %r{}, i32 {})",value.0,kind(field.ty)).expect("String write");
                            }
                            writeln!(ir, "  %closure_payload{r} = call i64 @rava_record_seal(i64 %closure_env{r})").expect("String write");
                            (format!("%closure_payload{r}"), environment_kind)
                        } else {
                            ("0".into(), 5)
                        };
                        writeln!(ir, "  %r{r} = call i64 @rava_variant_new(i32 {}, i32 {}, i64 {payload}, i32 {payload_kind})", kind(Type::Variant(construction.variant)), construction.case).expect("String write");
                    } else {
                        writeln!(
                            ir,
                            "  call void @rava_task_stack_check(i64 {})",
                            task_frame_allowance(&program.functions()[function.0], arity)
                        )
                        .expect("String write");
                        // The program's own call into the bundled library names where a failure
                        // it leads to came from.
                        if !program.is_bundled(f.span)
                            && program.is_bundled(program.functions()[function.0].span)
                        {
                            writeln!(ir, "  call void @rava_program_site_v1(i32 {site})")
                                .expect("String write");
                        }
                        writeln!(
                            ir,
                            "  %r{r} = call fastcc i64 @rava_fn_{}({})",
                            function.0,
                            operands(arguments, arity)
                        )
                        .expect("String write");
                        diagnostics::set(ir, site);
                    }
                }
            }
            writeln!(
                ir,
                "  call void @rava_live_set(i32 {r}, i64 %r{r}, i32 {})",
                kind(f.registers[r].ty)
            )
            .expect("String write");
        }
        diagnostics::set(ir, sites.blocks[block_id].exit);
        match &block.terminator {
            Terminator::Trap => {
                writeln!(ir, "  call void @rava_invalid_function()\n  unreachable")
                    .expect("String write");
            }
            Terminator::Return(r) => {
                writeln!(
                    ir,
                    "  call void @rava_live_exit()\n  call void @rava_effect_exit()"
                )
                .expect("String write");
                let mut value = format!("%r{}", r.0);
                for level in 0..=depth {
                    let result = format!("%result{block_id}_{level}");
                    writeln!(
                        ir,
                        "  {result} = call i64 @rava_frame_leave(i64 {value}, i32 {})",
                        kind(f.result_type)
                    )
                    .expect("String write");
                    value = result;
                }
                writeln!(ir, "  ret i64 {value}").expect("String write");
            }
            Terminator::Jump { target, .. } => {
                writeln!(ir, "  br label %b{}", target.0).expect("String write");
            }
            Terminator::Branch { condition, yes, no } => {
                writeln!(ir,"  %branch{block_id} = icmp ne i64 %r{}, 0\n  br i1 %branch{block_id}, label %b{}, label %b{}",condition.0,yes.0,no.0).expect("String write");
            }
            Terminator::TailCall {
                function,
                arguments,
            } => {
                writeln!(ir, "  call void @rava_tail_begin()").expect("String write");
                for (r, p) in arguments
                    .iter()
                    .zip(&program.functions()[function.0].parameters)
                {
                    if p.ty.is_managed() {
                        writeln!(ir, "  call void @rava_tail_keep(i64 %r{})", r.0)
                            .expect("String write");
                    }
                }
                writeln!(
                    ir,
                    "  call void @rava_live_exit()\n  call void @rava_effect_exit()"
                )
                .expect("String write");
                for _ in 0..=depth {
                    writeln!(ir, "  call void @rava_tail_exit()").expect("String write");
                }
                writeln!(
                    ir,
                    "  call void @rava_task_stack_check(i64 {})",
                    task_frame_allowance(&program.functions()[function.0], arity)
                )
                .expect("String write");
                writeln!(ir,"  %tail{block_id} = musttail call fastcc i64 @rava_fn_{}({})\n  ret i64 %tail{block_id}",function.0,operands(arguments,arity)).expect("String write");
            }
        }
    }
    writeln!(ir, "}}\n").expect("String write");
}

/// Qualified Clang optimization setting for generated LLVM IR.
pub const NATIVE_OPTIMIZATION: &str = "-O0";

#[derive(Clone, Debug)]
pub struct Toolchain {
    pub clang: OsString,
    pub runtime: PathBuf,
}
impl Toolchain {
    pub fn discover() -> Result<Self, BuildError> {
        let clang = std::env::var_os("RAVA_CLANG").unwrap_or_else(|| OsString::from("clang"));
        let runtime = match std::env::var_os("RAVA_RUNTIME_LIB") {
            Some(path) => PathBuf::from(path),
            None => std::env::current_exe()
                .map_err(|e| {
                    failure::toolchain(
                        "RAVA_RUNTIME_LIB",
                        "Rava could not locate the compiler's runtime directory.",
                        &e.to_string(),
                    )
                })?
                .parent()
                .ok_or_else(|| {
                    failure::toolchain(
                        "RAVA_RUNTIME_LIB",
                        "The compiler has no parent directory for its runtime archive.",
                        "Set RAVA_RUNTIME_LIB to the archive built with this compiler.",
                    )
                })?
                .join("librava_runtime.a"),
        };
        Ok(Self { clang, runtime })
    }
}
/// A directory owned by one build or execution. It is removed on scope exit.
#[derive(Debug)]
pub struct TemporaryDirectory {
    path: PathBuf,
    reporting: Reporting,
    cleanup: bool,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Reporting {
    pub json: bool,
    pub color: rava_diagnostics::Color,
}
impl TemporaryDirectory {
    pub fn create(parent: &Path) -> Result<Self, BuildError> {
        Self::create_with_reporting(parent, Reporting::default())
    }
    pub fn create_with_reporting(parent: &Path, reporting: Reporting) -> Result<Self, BuildError> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| {
                failure::io(
                    "E_OUTPUT",
                    "choose a temporary directory name for",
                    parent,
                    e,
                )
            })?
            .as_nanos();
        for attempt in 0..100 {
            let path = parent.join(format!(
                ".rava-build-{}-{stamp}-{attempt}",
                std::process::id()
            ));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        reporting,
                        cleanup: true,
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(failure::io(
                        "E_OUTPUT",
                        "create a temporary build directory in",
                        parent,
                        e,
                    ));
                }
            }
        }
        Err(failure::output(
            "create temporary build directory",
            parent,
            "All 100 temporary build directory names were already in use.",
            "Choose another build directory or inspect stale .rava-build directories.",
        ))
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Retained directory guard and its actual owned path capacity.
    pub fn metadata_bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.path.capacity()
    }
    #[cfg(unix)]
    fn retain_after_identity_failure(&mut self, error: io::Error) {
        self.cleanup = false;
        self.report_cleanup(error);
    }
    fn report_cleanup(&self, error: io::Error) {
        use std::io::Write as _;
        let diagnostic = failure::cleanup(&self.path, error);
        let sources = rava_diagnostics::Sources::default();
        let mut stderr = std::io::stderr().lock();
        if self.reporting.json {
            let _ = writeln!(
                stderr,
                "{}",
                serde_json::json!({"success":true,"profile":"M06-04-tasks","diagnostics":[rava_diagnostics::diagnostic_json(&sources, &diagnostic)]})
            );
        } else {
            let _ = write!(
                stderr,
                "{}",
                rava_diagnostics::human(&diagnostic, &sources, self.reporting.color.stderr())
            );
        }
    }
}
impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        if self.cleanup
            && let Err(error) = fs::remove_dir_all(&self.path)
        {
            self.report_cleanup(error);
        }
    }
}
const MAX_TOOL_DETAIL: usize = 16 * 1024;
fn invoke(command: &mut Command, stage: failure::Stage) -> Result<(), BuildError> {
    use std::io::Read;
    use std::process::Stdio;
    let executable = command.get_program().to_owned();
    let mut child = command
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            failure::process(
                stage,
                &executable,
                failure::ToolFailure::Start,
                None,
                &e.to_string(),
                false,
            )
        })?;
    let mut captured = Vec::new();
    let mut truncated = false;
    let mut read_error = None;
    if let Some(mut stderr) = child.stderr.take() {
        let mut chunk = [0u8; 4096];
        loop {
            match stderr.read(&mut chunk) {
                Ok(0) => break,
                Ok(length) => {
                    let retained = length.min(MAX_TOOL_DETAIL - captured.len());
                    captured.extend_from_slice(&chunk[..retained]);
                    truncated |= retained < length;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    read_error = Some(e);
                    break;
                }
            }
        }
    }
    let status = child.wait().map_err(|e| {
        failure::process(
            stage,
            &executable,
            failure::ToolFailure::Wait,
            None,
            &e.to_string(),
            truncated,
        )
    })?;
    if let Some(error) = read_error {
        return Err(failure::process(
            stage,
            &executable,
            failure::ToolFailure::Capture,
            Some(status),
            &format!("Reading tool output failed: {error}"),
            truncated,
        ));
    }
    if !status.success() {
        return Err(failure::process(
            stage,
            &executable,
            failure::ToolFailure::Exit,
            Some(status),
            &String::from_utf8_lossy(&captured),
            truncated,
        ));
    }
    Ok(())
}
fn check_preparation(cancellation: &AtomicBool) -> Result<(), BuildError> {
    if cancellation.load(Ordering::Acquire) {
        return Err(failure::interrupted());
    }
    Ok(())
}
fn invoke_prepared(
    mut command: Command,
    stage: failure::Stage,
    cancellation: Option<&AtomicBool>,
) -> Result<(), BuildError> {
    let Some(cancellation) = cancellation else {
        return invoke(&mut command, stage);
    };
    let executable = command.get_program().to_owned();
    let report = rava_host::test_process::run_tool(command, cancellation, MAX_TOOL_DETAIL)
        .map_err(|error| failure::io("E_TOOLCHAIN", stage.name(), Path::new(&executable), error))?;
    if report.spawned
        && !report.cancelled
        && report.exit_code == Some(0)
        && report.signal.is_none()
        && report.fault.is_none()
        && report.settlement.leader_reaped
        && report.settlement.group_absent
    {
        return Ok(());
    }
    Err(failure::preparation(stage, &executable, &report))
}
pub fn build(
    program: &VerifiedProgram,
    output: &Path,
    toolchain: &Toolchain,
) -> Result<(), BuildError> {
    build_with_reporting(program, output, toolchain, Reporting::default())
}
pub fn build_with_reporting(
    program: &VerifiedProgram,
    output: &Path,
    toolchain: &Toolchain,
    reporting: Reporting,
) -> Result<(), BuildError> {
    let ir = emit(program)?;
    build_ir(ir, output, toolchain, reporting, None)
}
pub fn build_test(
    program: &VerifiedProgram,
    output: &Path,
    toolchain: &Toolchain,
    binding_digest: &str,
    cancellation: &AtomicBool,
) -> Result<(), BuildError> {
    check_preparation(cancellation)?;
    build_ir(
        emit_test(program, binding_digest)?,
        output,
        toolchain,
        Reporting::default(),
        Some(cancellation),
    )
}
fn build_ir(
    ir: String,
    output: &Path,
    toolchain: &Toolchain,
    reporting: Reporting,
    cancellation: Option<&AtomicBool>,
) -> Result<(), BuildError> {
    if let Some(cancellation) = cancellation {
        check_preparation(cancellation)?;
    }
    let output = if output.is_absolute() {
        output.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| failure::io("E_OUTPUT", "resolve the output path", output, e))?
            .join(output)
    };
    match fs::symlink_metadata(&output) {
        Ok(_) => {
            return Err(failure::output(
                "publish executable",
                &output,
                "An output already exists at the requested path.",
                "Choose a different output path; publishing preserves existing files.",
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(failure::io(
                "E_OUTPUT",
                "inspect the output path",
                &output,
                e,
            ));
        }
    }
    if output.file_name().is_none() {
        return Err(failure::output(
            "publish executable",
            &output,
            "The output path needs a file name.",
            "Supply -o followed by an executable file path.",
        ));
    }
    if !toolchain.runtime.is_file() {
        return Err(failure::toolchain(
            "RAVA_RUNTIME_LIB",
            "Rava could not find its native runtime archive.",
            &format!(
                "Expected `{}`. Build the workspace or set RAVA_RUNTIME_LIB to its librava_runtime.a.",
                toolchain.runtime.display()
            ),
        ));
    }
    let runtime = fs::canonicalize(&toolchain.runtime).map_err(|e| {
        failure::io(
            "E_TOOLCHAIN",
            "resolve the runtime archive",
            &toolchain.runtime,
            e,
        )
    })?;
    let directory = TemporaryDirectory::create_with_reporting(
        output.parent().ok_or_else(|| {
            failure::output(
                "publish executable",
                &output,
                "The output path has no parent directory.",
                "Supply a file path inside an existing directory.",
            )
        })?,
        reporting,
    )?;
    let source = directory.path.join("module.ll");
    let object = directory.path.join("module.o");
    let executable = directory.path.join("application");
    fs::write(&source, ir)
        .map_err(|e| failure::io("E_OUTPUT", "write generated native code to", &source, e))?;
    let mut compiler = Command::new(&toolchain.clang);
    compiler
        .args([
            "-Wno-override-module",
            NATIVE_OPTIMIZATION,
            "-x",
            "ir",
            "-c",
        ])
        .arg(&source)
        .arg("-o")
        .arg(&object);
    invoke_prepared(compiler, failure::Stage::Compile, cancellation)?;
    let mut linker = Command::new(&toolchain.clang);
    linker.arg(&object).arg(&runtime).arg("-o").arg(&executable);
    #[cfg(target_os = "macos")]
    linker.args(["-liconv"]);
    #[cfg(target_os = "linux")]
    linker.args(["-ldl", "-lpthread", "-lm", "-lrt", "-lutil"]);
    invoke_prepared(linker, failure::Stage::Link, cancellation)?;
    if let Some(cancellation) = cancellation {
        check_preparation(cancellation)?;
    }
    fs::hard_link(&executable, &output)
        .map_err(|e| failure::io("E_OUTPUT", "publish the executable at", &output, e))?;
    Ok(())
}

/// This native profile reserves stack slots for SSA values, generated instruction
/// temporaries, outgoing arguments and fixed frame overhead before a task call.
fn task_frame_allowance(function: &Function, arity: usize) -> u64 {
    (function.registers.len() as u64) * 128
        + function
            .blocks
            .iter()
            .map(|b| b.instructions.len() as u64)
            .sum::<u64>()
            * 64
        + (arity as u64) * 32
        + 16384
}

#[cfg(test)]
mod test_binding_diagnostics {
    use super::*;
    #[test]
    fn invalid_test_binding_has_registered_evidence_at_the_selected_entry() {
        let mut store = rava_source::SourceStore::default();
        store
            .add("other.rava", b"", rava_source::SourceLimit::default())
            .unwrap();
        let source = store
            .add(
                "check.rava",
                b"def main() ret Bool =\n  return true\n",
                rava_source::SourceLimit::default(),
            )
            .unwrap();
        let program = rava_compiler::compile(&source).unwrap();
        for digest in ["", "too-short", &"A".repeat(64)] {
            let diagnostic = emit_test(&program, digest).unwrap_err().diagnostic();
            assert_eq!(diagnostic.code, "E_TEST");
            source.slice(diagnostic.labels[0].span).unwrap();
            let explanation = diagnostic.explanation.unwrap();
            explanation.validate().unwrap();
            assert_eq!(
                explanation.reason,
                rava_source::diagnostic::Reason::TestEntry
            );
            for fact in explanation.facts {
                source.slice(fact.origin.unwrap()).unwrap();
            }
        }
        let ordinary = emit_test(&program, &"a".repeat(64)).unwrap();
        assert!(ordinary.contains("call i32 @rava_test_prepare(ptr @rava_test_binding, i64 64)"));
        assert!(!ordinary.contains("@rava_test_example_evidence"));
        assert!(!ordinary.contains("@rava_test_prepare_example_v1"));
    }
}
