//! Generated Rust for adapter compositions (Design 61 sections 3 and 4).
//!
//! `bindings` writes one adapter's bindings crate: `trait AdapterOperations`
//! with one associated function per operation, named `op_` plus the six-digit
//! operation index; a module of the same name per operation exporting
//! `Argument0`, `Argument1`, ... and `Output`; owned record and variant types
//! `types::Type0`, `Type1`, ... numbered by first encounter (operations in
//! order, each walked depth-first from its parameters to its result); the
//! operations' limits; and a dispatcher. Record fields are `field_0`, ...,
//! variant cases `Case0`, ...; an edge that closes a cycle of inline
//! aggregates is boxed. Authored names appear only in comments, so no
//! spelling can collide with a Rust identifier.
//!
//! `dispatcher` writes the composed set: `SET` routes each adapter index to
//! its bindings' dispatcher with the adapter crate's `Implementation`.
use rava_source::native::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

/// The crate name of one adapter's bindings; adapter crates depend on it by
/// this name.
pub fn bindings_package(adapter_key: &str) -> Result<String, NativeError> {
    let valid = !adapter_key.is_empty()
        && adapter_key.len() <= 64
        && adapter_key.starts_with(|c: char| c.is_ascii_lowercase())
        && adapter_key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !valid {
        return Err(NativeError::new(
            NativeReason::InvalidConfiguration,
            format!(
                "adapter key {adapter_key:?} must be lowercase ASCII letters, digits and hyphens, starting with a letter, to name its bindings crate"
            ),
        ));
    }
    Ok(format!("rava-adapter-bindings-{adapter_key}"))
}

/// A Rust library name from a package name.
pub fn library_name(package: &str) -> String {
    package.replace('-', "_")
}

fn unsupported(detail: impl Into<String>) -> NativeError {
    NativeError::new(NativeReason::InvalidConfiguration, detail)
}

/// The layouts of every value type, and the numbers of the aggregates.
struct Types<'a> {
    layouts: BTreeMap<&'a ClosedType, &'a Layout>,
    numbers: BTreeMap<&'a ClosedType, usize>,
    order: Vec<&'a ClosedType>,
}

impl<'a> Types<'a> {
    fn new(representations: &'a [Representation]) -> Result<Self, NativeError> {
        let mut types = Self {
            layouts: BTreeMap::new(),
            numbers: BTreeMap::new(),
            order: Vec::new(),
        };
        for representation in representations {
            for entry in &representation.types {
                match types.layouts.insert(&entry.value_type, &entry.layout) {
                    Some(previous) if previous != &entry.layout => {
                        return Err(unsupported(
                            "one type has two layouts in this adapter's representations",
                        ));
                    }
                    _ => {}
                }
                if matches!(entry.layout, Layout::Record { .. } | Layout::Variant { .. })
                    && !types.numbers.contains_key(&entry.value_type)
                {
                    types.numbers.insert(&entry.value_type, types.order.len());
                    types.order.push(&entry.value_type);
                }
            }
        }
        Ok(types)
    }

    fn layout(&self, ty: &ClosedType) -> Result<&'a Layout, NativeError> {
        self.layouts
            .get(ty)
            .copied()
            .ok_or_else(|| unsupported("a representation omits a reachable type"))
    }

    /// The aggregates a value of `ty` holds inline (not behind a Vec).
    fn inline(&self, ty: &'a ClosedType, out: &mut BTreeSet<&'a ClosedType>) {
        let Some(layout) = self.layouts.get(ty) else {
            return;
        };
        match layout {
            Layout::Record { fields } => {
                if out.insert(ty) {
                    for field in fields {
                        self.inline(&field.value_type, out);
                    }
                }
            }
            Layout::Variant { cases } => {
                if out.insert(ty) {
                    for payload in cases.iter().filter_map(|case| case.payload.as_ref()) {
                        self.inline(payload, out);
                    }
                }
            }
            Layout::Tuple { elements } => {
                for element in elements {
                    self.inline(element, out);
                }
            }
            _ => {}
        }
    }

    /// Whether a field of `owner` with type `field` must be boxed: the field
    /// reaches `owner` again through inline aggregates.
    fn boxed(&self, owner: &'a ClosedType, field: &'a ClosedType) -> bool {
        let mut reached = BTreeSet::new();
        self.inline(field, &mut reached);
        reached.contains(owner)
    }

    fn rust(&self, ty: &ClosedType) -> Result<String, NativeError> {
        Ok(match self.layout(ty)? {
            Layout::Unit => "()".into(),
            Layout::Bool => "bool".into(),
            Layout::Int => "crate::sdk::Integer".into(),
            Layout::Number => "crate::sdk::Rational".into(),
            Layout::String => "String".into(),
            Layout::Bytes => "crate::sdk::Bytes".into(),
            Layout::Natural => "crate::sdk::Natural".into(),
            Layout::Index => "crate::sdk::Index".into(),
            Layout::Position => "crate::sdk::Position".into(),
            Layout::List { element } => format!("Vec<{}>", self.rust(element)?),
            Layout::Tuple { elements } => match elements.as_slice() {
                [first, second] => format!("({}, {})", self.rust(first)?, self.rust(second)?),
                _ => return Err(unsupported("value-v1 tuples have two elements")),
            },
            Layout::Record { .. } | Layout::Variant { .. } => {
                format!("crate::types::Type{}", self.numbers[ty])
            }
        })
    }
}

/// A Rava-facing spelling of a closed type, for comments only.
fn display(ty: &ClosedType) -> String {
    match ty {
        ClosedType::Value {
            declaration,
            arguments,
        } => {
            let name = match declaration {
                TypeKey::Core { name, .. } => name.clone(),
                TypeKey::Declared { nominal } => nominal.declaration.join("."),
            };
            if arguments.is_empty() {
                name
            } else {
                format!(
                    "{name} of {}",
                    arguments.iter().map(display).collect::<Vec<_>>().join(", ")
                )
            }
        }
        ClosedType::Callback {
            parameters, result, ..
        } => format!(
            "Function({}) ret {}",
            parameters
                .iter()
                .map(|p| format!("{} of {}", p.label, display(&p.value_type)))
                .collect::<Vec<_>>()
                .join(", "),
            display(result)
        ),
    }
}

/// A comment line safe for any authored text.
fn comment(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn operation_name(index: usize) -> String {
    format!("op_{index:06}")
}

/// One adapter's generated bindings crate: its manifest and `src/lib.rs`.
pub struct GeneratedCrate {
    pub package: String,
    pub manifest: String,
    pub source: String,
}

/// The bindings crate of one adapter.
pub fn bindings(
    descriptor: &Descriptor,
    representations: &[Representation],
) -> Result<GeneratedCrate, NativeError> {
    let package = bindings_package(&descriptor.adapter_key)?;
    if representations.len() != descriptor.operations.len() {
        return Err(unsupported("each operation needs its representation"));
    }
    let types = Types::new(representations)?;
    let mut source = String::new();
    let w = &mut source;
    let _ = writeln!(
        w,
        "//! Generated bindings for adapter `{}` (Design 61 section 4). Do not edit.",
        comment(&descriptor.adapter_key)
    );
    let _ = writeln!(
        w,
        "#![allow(clippy::all, non_camel_case_types, unused_imports)]\n\npub use rava_adapter_sdk as sdk;\nuse sdk::Representable as _;\n"
    );
    // Owned aggregate types.
    let _ = writeln!(
        w,
        "pub mod types {{\n    use crate::sdk::Representable as _;"
    );
    for (number, ty) in types.order.iter().enumerate() {
        let _ = writeln!(w, "    /// `{}`", comment(&display(ty)));
        match types.layout(ty)? {
            Layout::Record { fields } => {
                let mut members = Vec::with_capacity(fields.len());
                for (index, field) in fields.iter().enumerate() {
                    let mut rust = types.rust(&field.value_type)?;
                    if types.boxed(ty, &field.value_type) {
                        rust = format!("Box<{rust}>");
                    }
                    members.push((index, field, rust));
                }
                let _ = writeln!(
                    w,
                    "    #[derive(Clone, Debug, PartialEq, Eq)]\n    pub struct Type{number} {{"
                );
                for (index, field, rust) in &members {
                    let _ = writeln!(
                        w,
                        "        /// `{}`\n        pub field_{index}: {rust},",
                        comment(&field.label)
                    );
                }
                let _ = writeln!(w, "    }}");
                let _ = writeln!(
                    w,
                    "    impl crate::sdk::Representable for Type{number} {{\n        fn into_value(self) -> crate::sdk::Value {{\n            crate::sdk::Value::Record(vec![{}])\n        }}",
                    members
                        .iter()
                        .map(|(index, _, _)| format!("self.field_{index}.into_value()"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                let _ = writeln!(
                    w,
                    "        fn from_value(value: crate::sdk::Value) -> Result<Self, crate::sdk::AdapterFault> {{\n            let crate::sdk::Value::Record(fields) = value else {{\n                return Err(crate::sdk::AdapterFault::invalid(\"record\"));\n            }};\n            if fields.len() != {} {{\n                return Err(crate::sdk::AdapterFault::invalid(\"record-fields\"));\n            }}\n            let mut fields = fields.into_iter();",
                    members.len()
                );
                let _ = writeln!(w, "            Ok(Self {{");
                for (index, _, _) in &members {
                    let _ = writeln!(
                        w,
                        "                field_{index}: crate::sdk::Representable::from_value(fields.next().expect(\"field\"))?,"
                    );
                }
                let _ = writeln!(w, "            }})\n        }}\n    }}");
            }
            Layout::Variant { cases } => {
                let _ = writeln!(
                    w,
                    "    #[derive(Clone, Debug, PartialEq, Eq)]\n    pub enum Type{number} {{"
                );
                let mut payloads = Vec::with_capacity(cases.len());
                for (index, case) in cases.iter().enumerate() {
                    let payload = match &case.payload {
                        None => None,
                        Some(payload) => {
                            let mut rust = types.rust(payload)?;
                            if types.boxed(ty, payload) {
                                rust = format!("Box<{rust}>");
                            }
                            Some(rust)
                        }
                    };
                    match &payload {
                        None => {
                            let _ = writeln!(
                                w,
                                "        /// `{}`\n        Case{index},",
                                comment(&case.name)
                            );
                        }
                        Some(rust) => {
                            let _ = writeln!(
                                w,
                                "        /// `{}`\n        Case{index}({rust}),",
                                comment(&case.name)
                            );
                        }
                    }
                    payloads.push(payload.is_some());
                }
                let _ = writeln!(w, "    }}");
                let _ = writeln!(
                    w,
                    "    impl crate::sdk::Representable for Type{number} {{\n        fn into_value(self) -> crate::sdk::Value {{\n            match self {{"
                );
                for (index, payload) in payloads.iter().enumerate() {
                    if *payload {
                        let _ = writeln!(
                            w,
                            "                Self::Case{index}(payload) => crate::sdk::Value::Variant {{ case: {index}, payload: Some(Box::new(payload.into_value())) }},"
                        );
                    } else {
                        let _ = writeln!(
                            w,
                            "                Self::Case{index} => crate::sdk::Value::Variant {{ case: {index}, payload: None }},"
                        );
                    }
                }
                let _ = writeln!(
                    w,
                    "            }}\n        }}\n        fn from_value(value: crate::sdk::Value) -> Result<Self, crate::sdk::AdapterFault> {{\n            match value {{"
                );
                for (index, payload) in payloads.iter().enumerate() {
                    if *payload {
                        let _ = writeln!(
                            w,
                            "                crate::sdk::Value::Variant {{ case: {index}, payload: Some(payload) }} => Ok(Self::Case{index}(crate::sdk::Representable::from_value(*payload)?)),"
                        );
                    } else {
                        let _ = writeln!(
                            w,
                            "                crate::sdk::Value::Variant {{ case: {index}, payload: None }} => Ok(Self::Case{index}),"
                        );
                    }
                }
                let _ = writeln!(
                    w,
                    "                crate::sdk::Value::Variant {{ case, .. }} if (case as usize) < {} => Err(crate::sdk::AdapterFault::invalid(\"variant-payload\")),\n                crate::sdk::Value::Variant {{ .. }} => Err(crate::sdk::AdapterFault::invalid(\"variant-case\")),\n                _ => Err(crate::sdk::AdapterFault::invalid(\"variant\")),\n            }}\n        }}\n    }}",
                    payloads.len()
                );
            }
            _ => unreachable!("only aggregates are numbered"),
        }
    }
    let _ = writeln!(w, "}}\n");
    // Operation modules and signatures.
    let mut signatures = Vec::with_capacity(descriptor.operations.len());
    for (index, operation) in descriptor.operations.iter().enumerate() {
        let name = operation_name(index);
        let signature = &operation.signature;
        let _ = writeln!(
            w,
            "/// Operation `{}` (bridge `{}`): ({}) ret {}.\npub mod {name} {{",
            comment(&operation.key),
            comment(&operation.bridge_binding),
            signature
                .parameters
                .iter()
                .map(|p| format!(
                    "{}: {}",
                    comment(&p.label),
                    comment(&display(&p.value_type))
                ))
                .collect::<Vec<_>>()
                .join(", "),
            comment(&display(&signature.result))
        );
        let mut parameters = Vec::with_capacity(signature.parameters.len());
        for (position, parameter) in signature.parameters.iter().enumerate() {
            match &parameter.value_type {
                ClosedType::Callback { result, .. } => {
                    let _ = writeln!(
                        w,
                        "    /// `{}`: a scoped callback; invoke it with its arguments in order.\n    pub type Argument{position}<'call> = crate::sdk::Callback<'call, {}>;",
                        comment(&parameter.label),
                        types.rust(result)?
                    );
                    parameters.push(true);
                }
                value => {
                    let _ = writeln!(
                        w,
                        "    /// `{}`\n    pub type Argument{position} = {};",
                        comment(&parameter.label),
                        types.rust(value)?
                    );
                    parameters.push(false);
                }
            }
        }
        let _ = writeln!(
            w,
            "    pub type Output = {};\n}}\n",
            types.rust(&signature.result)?
        );
        signatures.push((name, parameters));
    }
    // The trait the adapter implements.
    let _ = writeln!(
        w,
        "/// The adapter crate exports `pub type Implementation` implementing this trait.\npub trait AdapterOperations {{"
    );
    for ((name, parameters), operation) in signatures.iter().zip(&descriptor.operations) {
        let arguments: Vec<String> = parameters
            .iter()
            .enumerate()
            .map(|(position, callback)| {
                if *callback {
                    format!("arg_{position}: {name}::Argument{position}<'_>")
                } else {
                    format!("arg_{position}: {name}::Argument{position}")
                }
            })
            .collect();
        let _ = writeln!(
            w,
            "    /// Operation `{}`.\n    fn {name}(\n        context: &mut sdk::CallContext<'_>,{}\n    ) -> Result<{name}::Output, sdk::AdapterFault>;",
            comment(&operation.key),
            arguments
                .iter()
                .map(|argument| format!("\n        {argument},"))
                .collect::<String>()
        );
    }
    let _ = writeln!(w, "}}\n");
    // Limits, in operation order.
    let _ = writeln!(
        w,
        "/// Each operation's admitted limits, in operation order.\npub const LIMITS: [sdk::Limits; {}] = [",
        descriptor.operations.len()
    );
    for operation in &descriptor.operations {
        let l = &operation.limits;
        let _ = writeln!(
            w,
            "    sdk::Limits {{ input_bytes: {}, output_bytes: {}, scratch_bytes: {}, foreign_bytes: {}, value_nodes: {}, value_depth: {}, work_units: {}, callback_calls: {}, callback_depth: {}, checkpoint_work_gap: {} }},",
            l.input_bytes,
            l.output_bytes,
            l.scratch_bytes,
            l.foreign_bytes,
            l.value_nodes,
            l.value_depth,
            l.work_units,
            l.callback_calls,
            l.callback_depth,
            l.checkpoint_work_gap
        );
    }
    let _ = writeln!(w, "];\n");
    // The dispatcher.
    let _ = writeln!(
        w,
        "/// Route one checked call to the implementation.\npub fn dispatch<I: AdapterOperations>(\n    operation: u32,\n    arguments: Vec<sdk::Value>,\n    context: &mut sdk::CallContext<'_>,\n) -> Result<sdk::Value, sdk::AdapterFault> {{\n    let mut arguments = arguments.into_iter();\n    let mut next = move || arguments.next().ok_or(sdk::AdapterFault::implementation(\"arguments\"));\n    match operation {{"
    );
    for (index, (name, parameters)) in signatures.iter().enumerate() {
        let _ = writeln!(w, "        {index} => {{");
        for (position, callback) in parameters.iter().enumerate() {
            if *callback {
                let _ = writeln!(
                    w,
                    "            let arg_{position} = match next()? {{\n                sdk::Value::Callback(slot) => sdk::Callback::bind(slot, context),\n                _ => return Err(sdk::AdapterFault::implementation(\"argument\")),\n            }};"
                );
            } else {
                let _ = writeln!(
                    w,
                    "            let arg_{position} = <{name}::Argument{position} as sdk::Representable>::from_value(next()?)\n                .map_err(|_| sdk::AdapterFault::implementation(\"argument\"))?;"
                );
            }
        }
        let _ = writeln!(
            w,
            "            I::{name}(context{}).map(sdk::Representable::into_value)\n        }}",
            (0..parameters.len())
                .map(|position| format!(", arg_{position}"))
                .collect::<String>()
        );
    }
    let _ = writeln!(
        w,
        "        _ => Err(sdk::AdapterFault::implementation(\"operation\")),\n    }}\n}}"
    );
    let manifest = format!(
        "[package]\nname = \"{package}\"\nversion = \"1.0.0\"\nedition = \"2024\"\npublish = false\n\n[lib]\npath = \"src/lib.rs\"\n\n[dependencies]\nrava-adapter-sdk = \"1\"\n"
    );
    Ok(GeneratedCrate {
        package,
        manifest,
        source,
    })
}

/// One adapter of a composed set: its bindings library and its adapter
/// crate's library.
pub struct ComposedAdapter {
    pub bindings_library: String,
    pub adapter_library: String,
}

/// The composed set's dispatcher source.
pub fn dispatcher(digest: &str, qualification: bool, adapters: &[ComposedAdapter]) -> String {
    let mut source = String::new();
    let w = &mut source;
    let _ = writeln!(
        w,
        "//! Generated adapter set {digest} (Design 61 section 3). Do not edit.\n#![allow(clippy::all)]\n\nuse rava_adapter_sdk as sdk;\n\npub struct Set;\n/// The composed set the guard registers and the runner serves.\npub static SET: Set = Set;\n\nimpl sdk::AdapterSet for Set {{\n    fn digest(&self) -> &'static str {{\n        \"{digest}\"\n    }}\n    fn qualification(&self) -> bool {{\n        {qualification}\n    }}\n    fn limits(&self, adapter: u32, operation: u32) -> Option<sdk::Limits> {{\n        match adapter {{"
    );
    for (index, adapter) in adapters.iter().enumerate() {
        let _ = writeln!(
            w,
            "            {index} => {}::LIMITS.get(operation as usize).copied(),",
            adapter.bindings_library
        );
    }
    let _ = writeln!(
        w,
        "            _ => None,\n        }}\n    }}\n    fn call(\n        &self,\n        adapter: u32,\n        operation: u32,\n        arguments: Vec<sdk::Value>,\n        context: &mut sdk::CallContext<'_>,\n    ) -> Result<sdk::Value, sdk::AdapterFault> {{\n        match adapter {{"
    );
    for (index, adapter) in adapters.iter().enumerate() {
        let _ = writeln!(
            w,
            "            {index} => {}::dispatch::<{}::Implementation>(operation, arguments, context),",
            adapter.bindings_library, adapter.adapter_library
        );
    }
    let _ = writeln!(
        w,
        "            _ => Err(sdk::AdapterFault::implementation(\"adapter\")),\n        }}\n    }}\n}}"
    );
    source
}
