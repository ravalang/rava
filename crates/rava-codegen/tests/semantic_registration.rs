use rava_core::{Type, concepts::*, source_ownership::*};
use rava_source::{
    SourceLimit, SourceStore,
    identity::{ModuleIdentity, SymbolKey, SymbolKind},
};
use sha2::{Digest, Sha256};
use std::sync::Arc;

fn pure_program() -> rava_core::VerifiedProgram {
    let source = SourceStore::default()
        .add(
            "pure.rava",
            b"def main() ret Int =\n  return 42\n",
            SourceLimit::default(),
        )
        .unwrap();
    let compiled = rava_compiler::compile(&source).unwrap();
    assert_eq!(compiled.functions().len(), 1);
    let span = compiled.functions()[0].span;
    let module = ModuleIdentity::Standalone { domain: None };
    let key = SymbolKey {
        module: module.clone(),
        kind: SymbolKind::Function,
        name: vec!["main".into()],
    };
    let ownership = Arc::new(
        SourceOwnershipTable::new(vec![SourceOwnership {
            snapshot: source.clone(),
            content_digest: format!("{:x}", Sha256::digest(source.text().as_bytes())),
            module,
            declarations: vec![SourceDeclaration {
                key: key.clone(),
                kind: SymbolKind::Function,
                declaration_span: span,
            }],
        }])
        .unwrap(),
    );
    let declaration = ownership.declaration(&key).unwrap();
    let origin = FunctionOrigin::Source(SourceFunctionOrigin {
        declaration: key.clone(),
        type_arguments: vec![],
        derivation: SourceDerivation::Body,
        source: declaration.snapshot_ref(),
        declaration_span: span,
    });
    let comparison_plans = [
        Type::Int,
        Type::Bool,
        Type::Unit,
        Type::Number,
        Type::String,
    ]
    .into_iter()
    .flat_map(|ty| {
        [ComparisonCapability::Equality, ComparisonCapability::Order].map(move |capability| {
            ComparisonPlan {
                ty,
                capability,
                kind: if capability == ComparisonCapability::Equality
                    || matches!(ty, Type::Int | Type::Number | Type::String)
                {
                    PlanKind::Legacy
                } else {
                    PlanKind::None
                },
            }
        })
    })
    .collect();
    verify_with_concepts(
        compiled.functions().to_vec(),
        vec![],
        vec![],
        vec![],
        &[source],
        ConceptInput {
            ownership,
            source_concepts: vec![],
            function_origins: vec![origin],
            comparison_plans,
        },
    )
    .unwrap()
}
#[test]
fn pure_concept_program_emits_required_version_guard_and_empty_table() {
    let program = pure_program();
    let ir = rava_codegen::emit(&program).unwrap();
    let guard = format!("call void @{}()", registration::SYMBOL);
    assert!(ir.contains(&guard));
    let table = ir.find("call void @rava_semantics_register_v1(").unwrap();
    let seal = ir.find("call void @rava_record_schemas_seal()").unwrap();
    assert!(ir.find(&guard).unwrap() < table && table < seal);
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "42\n"
    );
}

#[test]
fn pure_concept_program_requires_the_paired_native_semantics_identity() {
    let program = pure_program();
    let directory = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let profile = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let mut toolchain = rava_codegen::Toolchain {
        clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
        runtime: profile.join("librava_runtime.a"),
    };
    // The complete gate builds the paired runtime archive before native tests.
    let executable = directory.path().join("paired");
    rava_codegen::build(&program, &executable, &toolchain).unwrap();
    let output = std::process::Command::new(&executable).output().unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(output.stdout, b"42\n");

    let mut archive = std::fs::read(&toolchain.runtime).unwrap();
    let symbol = registration::SYMBOL.as_bytes();
    let positions: Vec<_> = archive
        .windows(symbol.len())
        .enumerate()
        .filter_map(|(position, bytes)| (bytes == symbol).then_some(position))
        .collect();
    assert!(!positions.is_empty(), "paired runtime semantic guard");
    for position in positions {
        // Equal-length substitution preserves every archive/object offset.
        archive[position + symbol.len() - 1] = if symbol[symbol.len() - 1] == b'0' {
            b'1'
        } else {
            b'0'
        };
    }
    toolchain.runtime = directory.path().join("mismatched-runtime.a");
    std::fs::write(&toolchain.runtime, archive).unwrap();
    let unpublished = directory.path().join("mismatched");
    let error = rava_codegen::build(&program, &unpublished, &toolchain).unwrap_err();
    assert_eq!(error.code, "E_TOOLCHAIN");
    let explanation = error.diagnostic().explanation.unwrap();
    assert!(
        explanation.facts.iter().any(|fact| matches!(
            &fact.value,
            rava_source::diagnostic::FactValue::External { operation, detail }
                if operation == "link native executable" && detail.contains(registration::SYMBOL)
        )),
        "the link failure names {}; the facts were {:#?}",
        registration::SYMBOL,
        explanation.facts
    );
    assert!(!unpublished.exists());
}
