//! Complete candidates retain genuine originals and publish no checker tables.
use super::*;
use crate::elaboration::{
    Requirement, Signature,
    checked_rows::{
        headers::{
            prepared::install::callables::{callables, signature_for_test, workspace_bytes},
            slots::{CallableCandidate, admit_callable},
        },
        storage::RetainedSize,
        store::FamilyOwner,
    },
};
use rava_core::source_ownership::SourceDerivation;
use rava_source::identity::InlineType;
mod representative;

const CALLABLE_SOURCE: &str = r#"domain Child
public type Node has
  next of Option of Node
public type Duo with any First, Second has
  left of First
  and right of Second
public closed type Box with any A, B has
  value of A
  supports equality using function box key
rule positive for Int =
  it > 0
public rule nonnegative for Int =
  it >= 0
let amount be 7
public def read amount() ret Int =
  return amount
public def keep with any Element(from value of Element) ret Element =
  return value
public def other with any Element(from value of Element) ret Element =
  return value
public def box key with any Y, X(from box of Box of (X, Y)) ret X where X supports equality =
  return box.value
public def accept(value of Int) ret Outcome of (Validated of Int by positive) because RuleViolation of (Int) =
  return value must satisfy positive
"#;

fn row(identities: &Identities<'_, '_>, name: &str) -> usize {
    identities
        .rows
        .iter()
        .position(|row| row.header.key().name == [name])
        .unwrap()
}

// SignatureOrigins remain shared with the store. Rebound Ty::Rigid names own
// their copied Arc backing; the independent visitor measures it once per Arc.
fn ty_storage(value: &Ty, size: &mut RetainedSize<'_>) {
    match value {
        Ty::Named(name, arguments) => {
            size.text(name).unwrap();
            size.vector(arguments).unwrap();
            for argument in arguments {
                ty_storage(argument, size);
            }
        }
        Ty::Function(parameters, result, _) => {
            size.vector(parameters).unwrap();
            for (label, ty) in parameters {
                size.text(label).unwrap();
                ty_storage(ty, size);
            }
            size.boxed(result.as_ref()).unwrap();
            ty_storage(result, size);
        }
        Ty::Rigid { name, .. } => size.shared(name, |_, _| Ok(())).unwrap(),
        Ty::Int | Ty::Number | Ty::String | Ty::Bool | Ty::Unit | Ty::Never | Ty::Var(_) => {}
    }
}

fn signature_storage(value: &Signature, size: &mut RetainedSize<'_>) {
    size.vector(&value.parameters).unwrap();
    for (label, ty) in &value.parameters {
        size.text(label).unwrap();
        ty_storage(ty, size);
    }
    ty_storage(&value.result, size);
    size.vector(&value.rigids).unwrap();
    size.vector(&value.generic_names).unwrap();
    for name in &value.generic_names {
        size.text(name).unwrap();
    }
    size.vector(&value.constraints).unwrap();
    for (ty, _) in &value.constraints {
        ty_storage(ty, size);
    }
}

fn retained_size(value: CallableCandidate, at: Span) -> usize {
    let fragments = |_: &rava_source::SourceFragment| false;
    let mut size = RetainedSize::new(MAXIMUM, at, &fragments);
    size.add(size_of::<CallableCandidate>()).unwrap();
    let (_, signatures, slots) = value.into_parts();
    size.vector(&signatures).unwrap();
    for signature in &signatures {
        signature_storage(signature, &mut size);
    }
    slots.add_storage(&mut size).unwrap();
    size.bytes()
}

#[test]
fn complete_local_candidate_keeps_ordinals_alternative_provenance_and_every_form() {
    with_source(CALLABLE_SOURCE, |imports, calls, retained| {
        let store_bytes = imports.store.metadata_bytes();
        let imports_bytes = imports.metadata_bytes();
        let mut budget = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        let context = identities
            .rebinding(&mut budget, &mut imports.work)
            .unwrap();
        let before = budget.used();
        let candidate = callables(
            &identities,
            &context,
            calls,
            imports.store,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        assert_eq!(candidate.first_ordinal(), 17);
        assert_eq!(candidate.signatures().len(), 6);
        assert_eq!(budget.used(), before + candidate.metadata_bytes());
        assert!(candidate.peak_metadata_bytes() > candidate.metadata_bytes());
        assert!(candidate.signature(16).is_none());
        assert!(candidate.signature(23).is_none());
        assert!(candidate.slots().get(16).is_none());
        let projection = context
            .receiving_projection(budget.span(), budget.used(), &mut |count| {
                imports.work.step(count)
            })
            .unwrap();
        let projection_bytes = projection.metadata_bytes();
        budget.reserve(projection.peak_metadata_bytes()).unwrap();
        budget.release(projection.peak_metadata_bytes() - projection_bytes);
        for declared in &identities.rows {
            let Some(ordinal) = declared.ordinal else {
                continue;
            };
            let signature = candidate.signature(ordinal).unwrap();
            let slot = candidate.slots().get(ordinal).unwrap();
            let members = imports
                .store
                .members(slot.family(), declared.header.declaration_span())
                .unwrap();
            assert_eq!(members.len(), 2);
            let first = imports
                .store
                .function(&members[0], declared.header.declaration_span())
                .unwrap();
            assert!(Arc::ptr_eq(
                &signature.origins,
                &first.function().signature.origins
            ));
            assert_eq!(slot.origin().declaration, first.origin().declaration);
            assert_eq!(slot.origin().source, first.origin().source);
            assert_eq!(
                slot.origin().declaration_span,
                first.origin().declaration_span
            );
            assert_eq!(slot.origin().derivation, SourceDerivation::Body);
            assert_eq!(slot.origin().rigids, signature.rigids);
            assert_eq!(
                signature.origins.parameters,
                first.function().signature.origins.parameters
            );
            assert_eq!(
                signature.origins.result,
                first.function().signature.origins.result
            );
            assert_eq!(
                signature.origins.constraints,
                first.function().signature.origins.constraints
            );
            assert_eq!(
                signature.origins.effects,
                first.function().signature.origins.effects
            );
            assert_eq!(
                signature.generic_names,
                first.function().signature.generic_names
            );
            assert_eq!(signature.effects, first.function().signature.effects);
            assert_eq!(
                signature.rigids,
                identities.rigids[declared.parameters.clone()]
                    .iter()
                    .map(|rigid| rigid.id)
                    .collect::<Vec<_>>()
            );
            for token in members {
                let member = imports
                    .store
                    .function(token, declared.header.declaration_span())
                    .unwrap();
                let original = &member.function().signature;
                assert_eq!(signature.parameters.len(), original.parameters.len());
                for ((label, actual), (expected_label, expected)) in
                    signature.parameters.iter().zip(&original.parameters)
                {
                    assert_eq!(label, expected_label);
                    let received = projection
                        .project_with_work(
                            actual,
                            declared.header.key(),
                            &signature.rigids,
                            declared.header.declaration_span(),
                            budget.used(),
                            &mut |count| imports.work.step(count),
                        )
                        .unwrap();
                    let checked = member
                        .canonical_type(
                            expected,
                            member.origin().declaration_span,
                            budget.used() + received.metadata_bytes(),
                        )
                        .unwrap();
                    assert_eq!(received.value(), checked.value());
                }
                let received = projection
                    .project_with_work(
                        &signature.result,
                        declared.header.key(),
                        &signature.rigids,
                        declared.header.declaration_span(),
                        budget.used(),
                        &mut |count| imports.work.step(count),
                    )
                    .unwrap();
                let checked = member
                    .canonical_type(
                        &original.result,
                        member.origin().declaration_span,
                        budget.used() + received.metadata_bytes(),
                    )
                    .unwrap();
                assert_eq!(received.value(), checked.value());
                drop(checked);
                drop(received);
                assert_eq!(signature.constraints.len(), original.constraints.len());
                for ((actual, required), (expected, requirement)) in
                    signature.constraints.iter().zip(&original.constraints)
                {
                    assert_eq!(required, requirement);
                    let received = projection
                        .project_with_work(
                            actual,
                            declared.header.key(),
                            &signature.rigids,
                            declared.header.declaration_span(),
                            budget.used(),
                            &mut |count| imports.work.step(count),
                        )
                        .unwrap();
                    let original = member
                        .canonical_type(
                            expected,
                            member.origin().declaration_span,
                            budget.used() + received.metadata_bytes(),
                        )
                        .unwrap();
                    assert_eq!(received.value(), original.value());
                }
            }
            let last = imports
                .store
                .function(&members[1], declared.header.declaration_span())
                .unwrap();
            assert_ne!(first.origin().source.file, last.origin().source.file);
            assert_ne!(
                first.origin().source.content_digest,
                last.origin().source.content_digest
            );
        }
        let selected = identity(&identities, "box key");
        let signature = candidate.signature(selected.ordinal.unwrap()).unwrap();
        assert_eq!(signature.generic_names, ["Y", "X"]);
        assert_eq!(signature.constraints.len(), 1);
        assert!(
            matches!(&signature.constraints[0], (Ty::Rigid { id, .. }, Requirement::Equality)
            if *id == signature.rigids[1])
        );
        let keep = candidate
            .signature(identity(&identities, "keep").ordinal.unwrap())
            .unwrap();
        let other = candidate
            .signature(identity(&identities, "other").ordinal.unwrap())
            .unwrap();
        assert_eq!(keep.generic_names, other.generic_names);
        assert_ne!(keep.rigids, other.rigids);
        assert_ne!(keep.result, other.result);
        for (name, signature) in [("keep", keep), ("other", other)] {
            let declaration = identity(&identities, name);
            let original = &identities.rigids[declaration.parameters.start];
            let Ty::Rigid { id, name } = &signature.result else {
                panic!("the original generic result retains its receiving rigid");
            };
            assert_eq!(*id, original.id);
            assert_eq!(name.as_ref(), original.name.as_ref());
            assert!(!Arc::ptr_eq(name, &original.name));
            let Ty::Rigid {
                name: parameter, ..
            } = &signature.parameters[0].1
            else {
                panic!("the original generic parameter retains its receiving rigid");
            };
            assert!(!Arc::ptr_eq(parameter, &original.name));
            assert!(!Arc::ptr_eq(parameter, name));
        }
        let private = identity(&identities, "positive");
        assert!(private.ordinal.is_none() && private.family.is_none());
        let accepted = candidate
            .signature(identity(&identities, "accept").ordinal.unwrap())
            .unwrap();
        assert!(format!("{:?}", accepted.result).contains(private.name));
        drop(projection);
        budget.release(projection_bytes);
        let actual = candidate.metadata_bytes();
        assert_eq!(actual, retained_size(candidate, budget.span()));
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
        assert_eq!(imports.metadata_bytes(), imports_bytes);
    });
}

#[test]
fn private_initializer_stays_original_and_private_rule_stays_identity_only() {
    with_source(CALLABLE_SOURCE, |imports, calls, retained| {
        let mut budget = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        let context = identities
            .rebinding(&mut budget, &mut imports.work)
            .unwrap();
        let candidate = callables(
            &identities,
            &context,
            calls,
            imports.store,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        assert!(
            !identities
                .rows
                .iter()
                .any(|row| row.header.key().name == ["amount"])
        );
        let read = identity(&identities, "read amount");
        let family = read.family.unwrap();
        let FamilyOwner::Local(dependency) = &family.owner else {
            panic!("Local family")
        };
        let rows = imports
            .store
            .dependency_rows(dependency, read.header.declaration_span())
            .unwrap();
        for row in rows {
            let checked = imports
                .store
                .row(row, read.header.declaration_span())
                .unwrap();
            let checker = checked.view().checker();
            let origin = checker
                .functions
                .iter()
                .flatten()
                .filter_map(|function| function.source_origin.as_ref())
                .find(|origin| {
                    origin.declaration.kind == SymbolKind::Constant
                        && origin.declaration.name == ["amount"]
                })
                .unwrap();
            let initializer = checked
                .function(
                    &origin.declaration,
                    &SourceDerivation::SourceLowering { ordinal: 0 },
                )
                .unwrap();
            let original = initializer
                .canonical_type_with_work(
                    &initializer.function().signature.result,
                    initializer.origin().declaration_span,
                    budget.used(),
                    &mut |count| imports.work.step(count),
                )
                .unwrap();
            assert!(
                matches!(original.value(), InlineType::Named { declaration, arguments, opaque: false }
                if declaration.name == ["Int"] && arguments.is_empty())
            );
            assert_eq!(
                initializer.origin().derivation,
                SourceDerivation::SourceLowering { ordinal: 0 }
            );
            assert!(
                identities
                    .rows
                    .iter()
                    .filter_map(|row| row.ordinal)
                    .all(
                        |ordinal| candidate.slots().get(ordinal).unwrap().origin().declaration
                            != initializer.origin().declaration
                    )
            );
        }
        assert!(identity(&identities, "positive").ordinal.is_none());
        let public_rule = identity(&identities, "nonnegative");
        let rule = candidate.signature(public_rule.ordinal.unwrap()).unwrap();
        assert_eq!(rule.parameters, [("value".into(), Ty::Int)]);
        assert_eq!(rule.result, Ty::Bool);
        assert_eq!(rule.effects, 0);
        assert!(
            rule.rigids.is_empty() && rule.generic_names.is_empty() && rule.constraints.is_empty()
        );
        assert_eq!(
            candidate.signature(read.ordinal.unwrap()).unwrap().result,
            Ty::Int
        );
    });
}

#[test]
fn complete_candidate_admits_repeated_exact_and_one_byte_short_live_peaks() {
    with_imports(|imports, calls, retained| {
        let mut first = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut first,
            &mut imports.work,
        )
        .unwrap();
        let context = identities.rebinding(&mut first, &mut imports.work).unwrap();
        let before = first.used();
        let candidate = callables(
            &identities,
            &context,
            calls,
            imports.store,
            &mut first,
            &mut imports.work,
        )
        .unwrap();
        let actual = candidate.metadata_bytes();
        let peak = candidate.peak_metadata_bytes();
        assert_eq!(first.used(), before + actual);
        assert_eq!(actual, retained_size(candidate, first.span()));
        assert!(peak > actual);
        assert!(MAXIMUM - peak >= before);
        let store_bytes = imports.store.metadata_bytes();
        let imports_bytes = imports.metadata_bytes();
        for _ in 0..3 {
            let mut exact = budget(imports, MAXIMUM - peak);
            let candidate = callables(
                &identities,
                &context,
                calls,
                imports.store,
                &mut exact,
                &mut imports.work,
            )
            .unwrap();
            assert_eq!(candidate.metadata_bytes(), actual);
            assert_eq!(candidate.peak_metadata_bytes(), peak);
            assert_eq!(exact.peak(), MAXIMUM);
            drop(candidate);
            let mut short = budget(imports, MAXIMUM - peak + 1);
            let error = callables(
                &identities,
                &context,
                calls,
                imports.store,
                &mut short,
                &mut imports.work,
            )
            .err()
            .unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert!(!error.labels.is_empty());
            assert!(error.labels.iter().all(|label| {
                label.span == short.span()
                    || imports
                        .sources
                        .iter()
                        .any(|source| source.snapshot().slice(label.span).is_ok())
            }));
            error.explanation.as_ref().unwrap().validate().unwrap();
            assert_eq!(imports.store.metadata_bytes(), store_bytes);
            assert_eq!(imports.metadata_bytes(), imports_bytes);
        }
    });
}

#[test]
fn complete_candidate_retains_the_same_cursor_at_exact_and_one_step_short_work() {
    for shortage in [0, 1] {
        with_imports(|imports, calls, retained| {
            let mut measured = budget(imports, retained);
            let identities = predeclare(
                &imports.semantic,
                imports.store,
                calls,
                17,
                713,
                &mut measured,
                &mut imports.work,
            )
            .unwrap();
            let context = identities
                .rebinding(&mut measured, &mut imports.work)
                .unwrap();
            let before = measured.used();
            let remaining = imports.work.remaining();
            let first = callables(
                &identities,
                &context,
                calls,
                imports.store,
                &mut measured,
                &mut imports.work,
            )
            .unwrap();
            let needed = remaining - imports.work.remaining();
            assert!(needed > 0 && imports.work.remaining() > needed);
            let bytes = first.metadata_bytes();
            let store_bytes = imports.store.metadata_bytes();
            let imports_bytes = imports.metadata_bytes();
            imports
                .work
                .step(imports.work.remaining() - needed + shortage)
                .unwrap();
            // The measured output stays live while the second complete candidate
            // is constructed, and its backing joins that candidate's baseline.
            let mut exact = budget(imports, before + bytes);
            let output = callables(
                &identities,
                &context,
                calls,
                imports.store,
                &mut exact,
                &mut imports.work,
            );
            if shortage == 0 {
                let output = output.unwrap();
                assert_eq!(output.metadata_bytes(), bytes);
                assert_eq!(output.signatures().len(), first.signatures().len());
            } else {
                let error = output.err().unwrap();
                assert_eq!(error.code, "E_LIMIT");
                assert_eq!(error.labels[0].span, exact.span());
                error.explanation.as_ref().unwrap().validate().unwrap();
            }
            assert_eq!(imports.work.remaining(), 0);
            assert_eq!(imports.work.step(1).err().unwrap().code, "E_LIMIT");
            assert_eq!(imports.store.metadata_bytes(), store_bytes);
            assert_eq!(imports.metadata_bytes(), imports_bytes);
        });
    }
}

#[test]
fn sealed_signature_refusals_keep_original_anchors_and_leave_the_store_unchanged() {
    for failure in 0..6 {
        with_source(CALLABLE_SOURCE, |imports, calls, retained| {
            let store_bytes = imports.store.metadata_bytes();
            let imports_bytes = imports.metadata_bytes();
            let mut budget = budget(imports, retained);
            let identities = predeclare(
                &imports.semantic,
                imports.store,
                calls,
                17,
                713,
                &mut budget,
                &mut imports.work,
            )
            .unwrap();
            let context = identities
                .rebinding(&mut budget, &mut imports.work)
                .unwrap();
            budget.reserve(workspace_bytes()).unwrap();
            let view = identities
                .callable_identity(row(&identities, "keep"), budget.span(), &mut |count| {
                    imports.work.step(count)
                })
                .unwrap()
                .unwrap();
            let other = identities
                .callable_identity(row(&identities, "other"), budget.span(), &mut |count| {
                    imports.work.step(count)
                })
                .unwrap()
                .unwrap();
            let mut signature = signature_for_test(
                &view,
                &context,
                imports.store,
                &mut budget,
                &mut imports.work,
            )
            .unwrap();
            match failure {
                0 => signature.rigids[0] = other.rigids()[0].id,
                1 => signature.result = other.parameters()[0].clone(),
                2 => signature.result = Ty::Var(usize::MAX),
                3 => {
                    let member = imports
                        .store
                        .function(
                            &imports
                                .store
                                .members(other.family(), other.header().declaration_span())
                                .unwrap()[0],
                            other.header().declaration_span(),
                        )
                        .unwrap();
                    signature.origins = Arc::clone(&member.function().signature.origins);
                }
                4 => signature.effects = 1,
                _ => {
                    let replacement =
                        crate::elaboration::checked_rows::headers::slots::copied_text(
                            "wrong label",
                            &mut budget,
                            &mut |count| imports.work.step(count),
                        )
                        .unwrap();
                    let old = std::mem::replace(&mut signature.parameters[0].0, replacement);
                    let bytes = old.capacity();
                    drop(old);
                    budget.release(bytes);
                }
            }
            let projection = context
                .receiving_projection(budget.span(), budget.used(), &mut |count| {
                    imports.work.step(count)
                })
                .unwrap();
            budget.reserve(projection.peak_metadata_bytes()).unwrap();
            budget.release(projection.peak_metadata_bytes() - projection.metadata_bytes());
            let remaining = imports.work.remaining();
            let error = admit_callable(
                signature,
                &view,
                calls.source_ownership().unwrap().unwrap(),
                &projection,
                imports.store,
                &mut budget,
                &mut |count| imports.work.step(count),
            )
            .err()
            .unwrap();
            assert_eq!(error.code, "E_METADATA", "failure {failure}");
            assert!(
                error
                    .labels
                    .iter()
                    .all(|label| label.span.file() == view.header().declaration_span().file())
            );
            assert!(imports.work.remaining() < remaining);
            assert_eq!(imports.store.metadata_bytes(), store_bytes);
            assert_eq!(imports.metadata_bytes(), imports_bytes);
        });
    }
}

#[test]
fn late_ordinal_and_callback_refusals_keep_the_whole_candidate_private() {
    with_source(CALLABLE_SOURCE, |imports, calls, retained| {
        let store_bytes = imports.store.metadata_bytes();
        let mut budget = budget(imports, retained);
        let mut identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        let last = identities
            .rows
            .iter()
            .rposition(|row| row.ordinal.is_some())
            .unwrap();
        let original = identities.rows[last].ordinal.replace(17).unwrap();
        let at = identities.rows[last].header.declaration_span();
        let context = identities
            .rebinding(&mut budget, &mut imports.work)
            .unwrap();
        let before = budget.used();
        let error = callables(
            &identities,
            &context,
            calls,
            imports.store,
            &mut budget,
            &mut imports.work,
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_METADATA");
        assert_eq!(error.labels[0].span, at);
        assert!(budget.used() > before);
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
        drop(context);
        identities.rows[last].ordinal = Some(original);
    });
    with_imports(|imports, calls, retained| {
        let mut budget = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        let context = identities
            .rebinding(&mut budget, &mut imports.work)
            .unwrap();
        budget.reserve(workspace_bytes()).unwrap();
        let view = identities
            .callable_identity(row(&identities, "keep"), budget.span(), &mut |count| {
                imports.work.step(count)
            })
            .unwrap()
            .unwrap();
        let signature = signature_for_test(
            &view,
            &context,
            imports.store,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        let projection = context
            .receiving_projection(budget.span(), budget.used(), &mut |count| {
                imports.work.step(count)
            })
            .unwrap();
        budget.reserve(projection.peak_metadata_bytes()).unwrap();
        budget.release(projection.peak_metadata_bytes() - projection.metadata_bytes());
        let marker = crate::package::diagnostics::limit(
            "callable callback marker",
            41,
            42,
            Some(view.header().declaration_span()),
        );
        let pointer = marker.message.as_ptr();
        let mut marker = Some(marker);
        let mut performed = 0;
        let error = admit_callable(
            signature,
            &view,
            calls.source_ownership().unwrap().unwrap(),
            &projection,
            imports.store,
            &mut budget,
            &mut |count| {
                imports.work.step(count)?;
                performed += count;
                Err(marker.take().unwrap())
            },
        )
        .err()
        .unwrap();
        assert_eq!(error.message.as_ptr(), pointer);
        assert_eq!(performed, 8);
        assert!(marker.is_none());
    });
}

#[test]
fn consuming_candidate_transfer_preserves_owned_heap_pointers() {
    with_source(CALLABLE_SOURCE, |imports, calls, retained| {
        let mut budget = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        let context = identities
            .rebinding(&mut budget, &mut imports.work)
            .unwrap();
        let candidate = callables(
            &identities,
            &context,
            calls,
            imports.store,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        let ordinal = identity(&identities, "keep").ordinal.unwrap();
        let signature = candidate.signature(ordinal).unwrap();
        let origin = candidate.slots().get(ordinal).unwrap().origin();
        let signature_pointers = (
            candidate.signatures().as_ptr(),
            signature.parameters.as_ptr(),
            signature.parameters[0].0.as_ptr(),
            signature.rigids.as_ptr(),
            signature.generic_names.as_ptr(),
            signature.generic_names[0].as_ptr(),
            Arc::as_ptr(&signature.origins),
        );
        let origin_pointers = (
            origin.declaration.name.as_ptr(),
            origin.declaration.name[0].as_ptr(),
            origin.source.content_digest.as_ptr(),
            origin.rigids.as_ptr(),
        );
        let before = budget.used();
        let (first, signatures, slots) = candidate.into_parts();
        let signature = &signatures[ordinal - first];
        let origin = slots.get(ordinal).unwrap().origin();
        assert_eq!(
            signature_pointers,
            (
                signatures.as_ptr(),
                signature.parameters.as_ptr(),
                signature.parameters[0].0.as_ptr(),
                signature.rigids.as_ptr(),
                signature.generic_names.as_ptr(),
                signature.generic_names[0].as_ptr(),
                Arc::as_ptr(&signature.origins),
            )
        );
        assert_eq!(
            origin_pointers,
            (
                origin.declaration.name.as_ptr(),
                origin.declaration.name[0].as_ptr(),
                origin.source.content_digest.as_ptr(),
                origin.rigids.as_ptr(),
            )
        );
        assert_eq!(budget.used(), before);
    });
}

#[test]
fn empty_callable_inventory_preserves_the_local_prefix_and_complete_receipt() {
    with_source("domain Child\n", |imports, calls, retained| {
        let mut budget = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        let context = identities
            .rebinding(&mut budget, &mut imports.work)
            .unwrap();
        let before = budget.used();
        let remaining = imports.work.remaining();
        let candidate = callables(
            &identities,
            &context,
            calls,
            imports.store,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        assert_eq!(candidate.first_ordinal(), 17);
        assert!(candidate.signatures().is_empty());
        assert!(candidate.signature(17).is_none());
        assert!(candidate.slots().get(17).is_none());
        assert_eq!(candidate.metadata_bytes(), size_of::<CallableCandidate>());
        assert_eq!(budget.used(), before + candidate.metadata_bytes());
        assert!(imports.work.remaining() < remaining);
        assert_eq!(
            retained_size(candidate, budget.span()),
            size_of::<CallableCandidate>()
        );
    });
}

#[test]
fn complete_captured_standard_candidate_joins_concrete_singleton_families() {
    use crate::{
        elaboration::checked_rows::{RowAuthorities, standard as standard_owner},
        package::local::all_rows::standard::{
            ParsedStandard, StandardPlan, test_support as standard_support,
        },
        standard::StandardContext,
    };
    let standard_context = StandardContext::from_root("/absent-receiving-callables");
    let modules = standard_support::modules(&["Rava.Arguments", "Rava.String"], &standard_context);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let local = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &local, 0).unwrap();
    let parsed = ParsedStandard::new(&modules, &standard_context, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let at = plans.plans()[0].sources()[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let standard = standard_owner::check_and_store(&mut store, &plan, 4096)
        .unwrap()
        .unwrap();
    let store_bytes = store.metadata_bytes();
    let extra = extra(&schedule, &local, &plans)
        + parsed.metadata_bytes()
        + plan.metadata_bytes()
        + standard.metadata_bytes();
    let routes = RowRoutes::new(&schedule, &plans.plans()[0], &store, &[], extra).unwrap();
    let mut imports = PreparedImports::new(&routes, &store, &[], Some(&standard), extra).unwrap();
    let calls = receiver::receiving(&imports);
    let retained = receiver::baseline(&imports, &calls, extra + routes.metadata_bytes());
    let mut budget = budget(&imports, retained + size_of::<Budget>());
    imports
        .validate_receiver(
            &calls,
            &RowAuthorities {
                originals: routes.plan().sources(),
                graph: None,
                example_imports: None,
            },
            &mut budget,
        )
        .unwrap();
    let identities = predeclare(
        &imports.semantic,
        &store,
        &calls,
        17,
        713,
        &mut budget,
        &mut imports.work,
    )
    .unwrap();
    let context = identities
        .rebinding(&mut budget, &mut imports.work)
        .unwrap();
    let before = budget.used();
    let candidate = callables(
        &identities,
        &context,
        &calls,
        &store,
        &mut budget,
        &mut imports.work,
    )
    .unwrap();
    let remaining = imports.work.remaining();
    assert!(remaining > 0);
    assert!(candidate.signatures().len() > 16);
    assert_eq!(candidate.signatures().len(), identities.next_ordinal - 17);
    assert_eq!(budget.used(), before + candidate.metadata_bytes());
    let projection = context
        .receiving_projection(at, budget.used(), &mut |_| Ok(()))
        .unwrap();
    for declared in &identities.rows {
        let Some(ordinal) = declared.ordinal else {
            continue;
        };
        let slot = candidate.slots().get(ordinal).unwrap();
        let signature = candidate.signature(ordinal).unwrap();
        let FamilyOwner::Standard(owner) = &slot.family().owner else {
            panic!("Standard family")
        };
        assert!(Arc::ptr_eq(&owner.token, &standard.token));
        let members = store
            .members(slot.family(), declared.header.declaration_span())
            .unwrap();
        assert_eq!(members.len(), 1);
        let original = store
            .function(&members[0], declared.header.declaration_span())
            .unwrap();
        let original_signature = &original.function().signature;
        assert!(Arc::ptr_eq(&signature.origins, &original_signature.origins));
        assert_eq!(slot.origin().source, original.origin().source);
        assert_eq!(
            slot.origin().declaration_span,
            original.origin().declaration_span
        );
        assert_eq!(signature.generic_names, original_signature.generic_names);
        assert_eq!(signature.effects, original_signature.effects);
        assert_eq!(
            signature.parameters.len(),
            original_signature.parameters.len()
        );
        for ((label, actual), (original_label, expected)) in signature
            .parameters
            .iter()
            .zip(&original_signature.parameters)
        {
            assert_eq!(label, original_label);
            let received = projection
                .project_with_work(
                    actual,
                    declared.header.key(),
                    &signature.rigids,
                    at,
                    budget.used() + projection.metadata_bytes(),
                    &mut |_| Ok(()),
                )
                .unwrap();
            let expected = original
                .canonical_type(
                    expected,
                    original.origin().declaration_span,
                    budget.used() + projection.metadata_bytes() + received.metadata_bytes(),
                )
                .unwrap();
            assert_eq!(received.value(), expected.value());
        }
        let received = projection
            .project_with_work(
                &signature.result,
                declared.header.key(),
                &signature.rigids,
                at,
                budget.used() + projection.metadata_bytes(),
                &mut |_| Ok(()),
            )
            .unwrap();
        let expected = original
            .canonical_type(
                &original_signature.result,
                original.origin().declaration_span,
                budget.used() + projection.metadata_bytes() + received.metadata_bytes(),
            )
            .unwrap();
        assert_eq!(received.value(), expected.value());
        assert!(plan.sources().iter().any(|source| {
            source.owner == &slot.origin().declaration.module
                && source
                    .source
                    .slice(
                        signature
                            .origins
                            .result
                            .unwrap_or(slot.origin().declaration_span),
                    )
                    .is_ok()
        }));
    }
    drop(projection);
    let actual = candidate.metadata_bytes();
    let peak = candidate.peak_metadata_bytes();
    assert_eq!(actual, retained_size(candidate, at));
    assert_eq!(store.metadata_bytes(), store_bytes);
    eprintln!(
        "receiving callables Standard: remaining_work={remaining}, retained={actual}, peak={peak}"
    );
}
