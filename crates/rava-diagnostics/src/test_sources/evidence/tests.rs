use super::*;
use rava_source::{
    SourceLimit, SourceStore,
    evidence::ObservationOrigin,
    identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind},
};
use std::cell::Cell;
pub(in crate::test_sources) struct Context {
    source: Arc<SourceSnapshot>,
    base: String,
    ty: PublicTypeIdentity,
    case: PublicCaseIdentity,
    operation: PublicOperationIdentity,
    calls: Cell<usize>,
}
impl EvidenceIdentityContext for Context {
    fn base_snapshot(&self) -> &str {
        &self.base
    }
    fn generated_source(&self) -> &SourceSnapshot {
        &self.source
    }
    fn check_type(&self, value: &PublicTypeIdentity) -> Result<(), IdentityError> {
        self.calls.set(self.calls.get() + 1);
        if value == &self.ty {
            Ok(())
        } else {
            Err(IdentityError::Name)
        }
    }
    fn check_case(&self, value: &PublicCaseIdentity) -> Result<(), IdentityError> {
        self.calls.set(self.calls.get() + 1);
        if value == &self.case {
            Ok(())
        } else {
            Err(IdentityError::Name)
        }
    }
    fn check_operation(&self, value: &PublicOperationIdentity) -> Result<(), IdentityError> {
        self.calls.set(self.calls.get() + 1);
        if value == &self.operation {
            Ok(())
        } else {
            Err(IdentityError::Name)
        }
    }
}
fn source(body: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add("example.rava", body.as_bytes(), SourceLimit::default())
        .unwrap()
}
pub(in crate::test_sources) fn context() -> Context {
    let owner = ModuleIdentity::Standalone {
        domain: Some("Example".into()),
    };
    let snapshot = Some("d".repeat(64));
    Context {
        source: source("x\r\n🌱é\n"),
        base: "c".repeat(64),
        ty: PublicTypeIdentity {
            snapshot: snapshot.clone(),
            form: InlineType::Named {
                declaration: SymbolKey {
                    module: owner.clone(),
                    kind: SymbolKind::Variant,
                    name: vec!["Problem".into()],
                },
                arguments: vec![],
                opaque: false,
            },
        },
        case: PublicCaseIdentity {
            snapshot: snapshot.clone(),
            key: SymbolKey {
                module: owner.clone(),
                kind: SymbolKind::Case,
                name: vec!["Problem".into(), "Bad".into()],
            },
        },
        operation: PublicOperationIdentity {
            snapshot,
            key: SymbolKey {
                module: owner,
                kind: SymbolKind::Function,
                name: vec!["perform".into()],
            },
        },
        calls: Cell::new(0),
    }
}
pub(in crate::test_sources) fn map(context: &Context) -> SourceMap {
    let mut map = SourceMap::new(context.base.clone()).unwrap();
    map.insert(
        "a".repeat(64),
        hash(context.source.text().as_bytes()),
        context.source.clone(),
    )
    .unwrap();
    map
}
pub(in crate::test_sources) fn value(context: &Context) -> Value {
    let mut explanation = Explanation::new(Reason::LibraryFailure);
    explanation.fact(
        FactValue::FailureReason {
            type_identity: context.ty.clone(),
            case_identity: Some(context.case.clone()),
        },
        Some(context.source.span(3..9).unwrap()),
    );
    explanation.fact(
        FactValue::FailureContext {
            operation: Some(context.operation.clone()),
            origin: ObservationOrigin::Caller,
            context_type: context.ty.clone(),
        },
        None,
    );
    let diagnostic = Diagnostic::at(
        "E_TEST",
        "R001",
        "example failure",
        context.source.span(3..9).unwrap(),
    )
    .explained(explanation);
    crate::diagnostic_json(&Sources::new([context.source.as_ref()]), &diagnostic)
}
#[test]
fn checked_example_type_case_and_operation_round_trip_with_original_ranges() {
    let context = context();
    let map = map(&context);
    let mut wire = value(&context);
    let original = wire.clone();
    assert!(map.into_portable(&mut wire).is_err());
    assert_eq!(wire, original);
    let evidence = map.with_evidence(&context).unwrap();
    evidence.into_portable(&mut wire).unwrap();
    assert_eq!(context.calls.get(), 4);
    assert_eq!(
        wire["explanation"]["facts"][0]["value"]["type_identity"]["snapshot"],
        "d".repeat(64)
    );
    assert_eq!(wire["labels"][0]["source"], "a".repeat(64));
    let restored = evidence
        .restore_at(&wire, "E_TEST", Some("R001"), &[])
        .unwrap();
    assert_eq!(restored.labels[0].span, context.source.span(3..9).unwrap());
    evidence.into_local_at(&mut wire, &[]).unwrap();
    for index in 0..2 {
        assert_eq!(
            wire["explanation"]["facts"][index]["value"],
            original["explanation"]["facts"][index]["value"]
        );
    }
    assert_eq!(wire["labels"][0]["file_id"], context.source.file().number());
    assert_eq!(wire["labels"][0]["column"], 1);
    assert_eq!(wire["labels"][0]["end_utf16_column"], 4);
}
#[test]
fn example_adapter_requires_matching_base_and_bound_exact_generated_source() {
    let mut context = context();
    let mut map = map(&context);
    context.base = "f".repeat(64);
    assert!(map.with_evidence(&context).is_err());
    context.base = "c".repeat(64);
    context.source = source("x\r\n🌱é\n");
    assert!(map.with_evidence(&context).is_err());
    map.bind_source(&context.source).unwrap();
    assert!(map.with_evidence(&context).is_ok());
    context.source = source("different body");
    assert!(map.bind_source(&context.source).is_err());
    assert!(map.with_evidence(&context).is_err());
}
#[test]
fn checked_identity_rejection_preserves_the_entire_diagnostic() {
    let context = context();
    let map = map(&context);
    let evidence = map.with_evidence(&context).unwrap();
    let original = value(&context);
    for pointer in [
        "/explanation/facts/0/value/type_identity/snapshot",
        "/explanation/facts/0/value/type_identity/form/declaration/module/domain",
        "/explanation/facts/0/value/case_identity/key/name/1",
        "/explanation/facts/1/value/operation/key/name/0",
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(pointer).unwrap() = if pointer.ends_with("snapshot") {
            "f".repeat(64).into()
        } else {
            "Different".into()
        };
        let before = changed.clone();
        assert!(evidence.into_portable(&mut changed).is_err(), "{pointer}");
        assert_eq!(changed, before);
    }
    let mut malformed = original.clone();
    malformed["explanation"]["facts"][0]["value"]["type_identity"]["form"]["declaration"]["name"] =
        serde_json::json!([]);
    context.calls.set(0);
    let before = malformed.clone();
    assert!(evidence.into_portable(&mut malformed).is_err());
    assert_eq!(context.calls.get(), 0);
    assert_eq!(malformed, before);
}
