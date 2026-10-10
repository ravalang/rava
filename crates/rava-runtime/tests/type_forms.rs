use rava_runtime::{RECORD_KIND_BASE as R, Runtime};
use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind};

fn form(name: String) -> InlineType {
    InlineType::Named {
        declaration: SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind: SymbolKind::Builtin,
            name: vec![name],
        },
        arguments: vec![],
        opaque: false,
    }
}
fn schema(runtime: &mut Runtime, kind: u32) {
    runtime.schema_begin(kind, 1).unwrap();
    runtime.schema_name(kind, None, 'N' as u32).unwrap();
    runtime.schema_field(kind, 0, 0).unwrap();
    for c in "value".chars() {
        runtime.schema_name(kind, Some(0), c as u32).unwrap();
    }
    runtime.type_role(kind, 6).unwrap();
    let InlineType::Named { declaration, .. } = form("Nat".into()) else {
        unreachable!()
    };
    runtime
        .type_nominal(
            kind,
            rava_core::NominalIdentity {
                declaration,
                arguments: vec![],
                public: true,
            },
        )
        .unwrap();

    for c in "Nat".chars() {
        runtime.type_label(kind, c as u32).unwrap();
    }
}

#[test]
fn forms_are_admitted_before_registration_and_borrowed_after_freeze() {
    let mut runtime = Runtime::default();
    schema(&mut runtime, R);
    let expected = form("Nat".into());
    let bytes = serde_json::to_vec(&expected).unwrap();
    assert!(
        runtime
            .type_form_json(R, &vec![b' '; 65_537], None)
            .is_err()
    );
    assert!(
        runtime
            .type_form_json(R, br#"{"kind":"opaque","token":0,"extra":true}"#, None)
            .is_err()
    );
    assert!(runtime.checked_type_form(R).is_none());
    runtime.type_form_json(R, &bytes, None).unwrap();
    assert!(runtime.type_form(R, expected.clone(), None).is_err());
    assert_eq!(runtime.checked_type_form(R), Some(&expected));
    runtime.seal_schemas().unwrap();
    assert!(runtime.type_form(R, expected.clone(), None).is_err());
    assert_eq!(runtime.checked_type_form(R), Some(&expected));
}

#[test]
fn shared_metadata_budget_and_role_consistency_are_checked() {
    let mut runtime = Runtime::default();
    let large = form("n".repeat(60_000));
    let mut admitted = 0;
    for i in 0..20 {
        let kind = R + i;
        schema(&mut runtime, kind);
        if runtime.type_form(kind, large.clone(), None).is_err() {
            assert!(runtime.checked_type_form(kind).is_none());
            break;
        }
        admitted += 1;
    }
    assert!((16..=17).contains(&admitted));
    let mut runtime = Runtime::default();
    schema(&mut runtime, R);
    runtime
        .type_form(R, InlineType::Opaque { token: 0 }, None)
        .unwrap();
    assert!(runtime.seal_schemas().is_err());
}

#[test]
fn sealing_rechecks_the_core_name_and_catalog_identity() {
    for wrong_catalog in [false, true] {
        let mut runtime = Runtime::default();
        schema(&mut runtime, R);
        let mut changed = form("Nat".into());
        let InlineType::Named { declaration, .. } = &mut changed else {
            unreachable!()
        };
        if wrong_catalog {
            declaration.module = ModuleIdentity::Core {
                catalog_digest: "f".repeat(64),
            };
        } else {
            declaration.name = vec!["Position".into()];
        }
        runtime.type_form(R, changed, None).unwrap();
        assert!(runtime.seal_schemas().is_err());
    }
}
