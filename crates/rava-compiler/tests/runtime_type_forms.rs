mod support;
use rava_core::TypeRole;
use rava_source::{
    SourceLimit, SourceStore,
    identity::{InlineType, ModuleIdentity, SymbolKind},
};

fn compile(text: &str) -> rava_core::VerifiedProgram {
    let source = SourceStore::default()
        .add("forms.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source).unwrap_or_else(|errors| panic!("{errors:#?}"))
}

#[test]
fn direct_source_retains_private_phantom_arguments_and_original_identity() {
    let program = compile(
        "domain Example\ntype Secret has\n  value of Int\npublic type Phantom with any T has\n  marker of Bool\ndef main() ret Phantom of (Secret) =\n  return Phantom {marker: true}\n",
    );
    let phantom = program
        .metadata()
        .iter()
        .find(|m| {
            m.nominal
                .as_ref()
                .is_some_and(|n| n.declaration.name == ["Phantom"])
        })
        .unwrap();
    let nominal = phantom.nominal.as_ref().unwrap();
    assert!(nominal.public);
    assert_eq!(
        nominal.declaration.module,
        ModuleIdentity::Standalone {
            domain: Some("Example".into())
        }
    );
    assert_eq!(nominal.arguments.len(), 1);
    let secret = program
        .metadata()
        .iter()
        .find(|m| m.ty.native_kind() == nominal.arguments[0])
        .unwrap();
    assert!(!secret.nominal.as_ref().unwrap().public);
    let InlineType::Named {
        declaration,
        arguments,
        opaque,
    } = phantom.form.as_ref().unwrap()
    else {
        panic!("named phantom")
    };
    assert_eq!(declaration, &nominal.declaration);
    assert!(!opaque);
    assert_eq!(arguments, &[secret.form.clone().unwrap()]);
    let InlineType::Named {
        declaration,
        arguments,
        ..
    } = &arguments[0]
    else {
        panic!("named private argument")
    };
    assert_eq!(declaration.name, ["Secret"]);
    assert!(arguments.is_empty());
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "Phantom of (Secret) { marker: true }\n"
    );
}

#[test]
fn function_and_validated_forms_preserve_checked_structure() {
    let program = compile(
        "domain Example\nrule positive for Int =\n  it > 0\ndef choose(value of Int) ret Outcome of (Validated of Int by positive) because RuleViolation of (Int) =\n  return value must satisfy positive\ndef main() ret Bool =\n  let callback be function choose\n  return when call callback(value: 42)\n    is perfect with value then\n      yield value.value == 42\n    is imperfect with issue then\n      yield false\n",
    );
    let function = program
        .metadata()
        .iter()
        .find(|m| {
            m.role == TypeRole::Function
                && matches!(m.form.as_ref(), Some(InlineType::Function { result, .. })
                    if matches!(result.as_ref(), InlineType::Named { declaration, .. }
                        if declaration.name == ["Outcome"]))
        })
        .unwrap();
    let InlineType::Function {
        parameters,
        result,
        effects,
    } = function.form.as_ref().unwrap()
    else {
        panic!("function form")
    };
    assert_eq!(parameters.len(), 1);
    assert_eq!(parameters[0].label, "value");
    assert!(effects.is_empty());
    let InlineType::Named {
        declaration,
        arguments,
        ..
    } = result.as_ref()
    else {
        panic!("Outcome")
    };
    assert_eq!(declaration.name, ["Outcome"]);
    assert!(
        matches!(&declaration.module, ModuleIdentity::Core { catalog_digest } if catalog_digest == rava_stdlib::CORE_CATALOG_DIGEST)
    );
    let InlineType::Validated {
        value,
        rule,
        fingerprint,
    } = &arguments[0]
    else {
        panic!("validated form")
    };
    assert_eq!(rule.kind, SymbolKind::Rule);
    assert_eq!(rule.name, ["positive"]);
    assert_eq!(
        rule.module,
        ModuleIdentity::Standalone {
            domain: Some("Example".into())
        }
    );
    assert!(rava_source::identity::valid_digest(fingerprint));
    assert_eq!(value.as_ref(), &parameters[0].ty);
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "true\n"
    );
}

fn reverify(program: &rava_core::VerifiedProgram, metadata: Vec<rava_core::TypeMetadata>) -> bool {
    support::reverify(
        program,
        program.functions().to_vec(),
        program.records().to_vec(),
        program.variants().to_vec(),
        metadata,
    )
    .is_ok()
}

#[test]
fn checked_forms_reject_substituted_arguments_core_names_and_catalogs() {
    let program = compile(
        "public type Phantom with any T has\n  marker of Bool\ndef main() ret Phantom of (Int) =\n  return Phantom {marker: true}\n",
    );
    assert!(reverify(&program, program.metadata().to_vec()));
    let mut metadata = program.metadata().to_vec();
    let phantom = metadata
        .iter_mut()
        .find(|m| {
            m.nominal
                .as_ref()
                .is_some_and(|n| n.declaration.name == ["Phantom"])
        })
        .unwrap();
    let InlineType::Named { arguments, .. } = phantom.form.as_mut().unwrap() else {
        unreachable!()
    };
    let InlineType::Named { declaration, .. } = &mut arguments[0] else {
        unreachable!()
    };
    declaration.name = vec!["String".into()];
    assert!(!reverify(&program, metadata));

    let program = compile("def main() ret List of Int =\n  return [42]\n");
    for wrong_catalog in [false, true] {
        let mut metadata = program.metadata().to_vec();
        let list = metadata
            .iter_mut()
            .find(|m| m.role == TypeRole::List)
            .unwrap();
        let InlineType::Named { declaration, .. } = list.form.as_mut().unwrap() else {
            unreachable!()
        };
        if wrong_catalog {
            declaration.module = ModuleIdentity::Core {
                catalog_digest: "f".repeat(64),
            };
        } else {
            declaration.name = vec!["Option".into()];
        }
        list.nominal.as_mut().unwrap().declaration = declaration.clone();
        assert!(!reverify(&program, metadata));
    }
}

#[test]
fn validated_forms_retain_the_checked_rule_visibility() {
    for (prefix, expected) in [("", false), ("public ", true)] {
        let program = compile(&format!(
            "{prefix}rule secret sentinel for Int =\n  it > 0\ndef main() ret Outcome of (Validated of Int by secret sentinel) because RuleViolation of (Int) =\n  return 42 must satisfy secret sentinel\n"
        ));
        let validated = program
            .metadata()
            .iter()
            .find(|m| m.role == TypeRole::Validated)
            .unwrap();
        assert_eq!(validated.rule_public, Some(expected));
        assert!(
            program
                .metadata()
                .iter()
                .filter(|m| m.role != TypeRole::Validated)
                .all(|m| m.rule_public.is_none())
        );
        assert!(reverify(&program, program.metadata().to_vec()));
        let mut metadata = program.metadata().to_vec();
        metadata
            .iter_mut()
            .find(|m| m.role == TypeRole::Validated)
            .unwrap()
            .rule_public = None;
        assert!(!reverify(&program, metadata));
    }
}
