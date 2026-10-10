use super::super::test_support::*;
use super::*;
use crate::package::local::all_rows::schedule::RowSchedule;
#[test]
fn alternative_rows_keep_distinct_bodies_with_equal_canonical_keys_and_ordinals() {
    let modules = modules(SIMPLE, &SIMPLE.replace("42", "6 times 7"));
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    let left = schedule.originals(instance, Some("left"), 0).unwrap();
    let right = schedule.originals(instance, Some("right"), 0).unwrap();
    let a = PreparedRow::new(&modules, &left, false);
    let b = PreparedRow::new(&modules, &right, true);
    let oa = [a.original()];
    let ob = [b.original()];
    let a = a.check(&oa);
    let b = b.check(&ob);
    let ia = CheckedRowIndex::new(&a, &left, 4096).unwrap();
    let ib = CheckedRowIndex::new(&b, &right, 4096).unwrap();
    assert_eq!(ia.instance(), ib.instance());
    assert_eq!(ia.row_name(), Some("left"));
    assert_eq!(ib.row_name(), Some("right"));
    let fa = ia.functions().next().unwrap();
    let fb = ib.functions().next().unwrap();
    assert!(fa != fb);
    assert_eq!(fa.ordinal, fb.ordinal);
    assert_eq!(fa.origin().declaration, fb.origin().declaration);
    assert_ne!(fa.origin().source.file, fb.origin().source.file);
    assert!(
        ia.function(&fa.origin().declaration, &fa.origin().derivation)
            .unwrap()
            == fa
    );
    assert_eq!(
        fa.canonical_type(&fa.function().signature.result, fa.function().span, 4096)
            .unwrap()
            .value(),
        fb.canonical_type(&fb.function().signature.result, fb.function().span, 4096)
            .unwrap()
            .value()
    );
}
#[test]
fn equal_bytes_from_inactive_paths_and_foreign_original_owners_refuse_attachment() {
    let modules = modules(SIMPLE, SIMPLE);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    let left = schedule.originals(instance, Some("left"), 0).unwrap();
    let right = schedule.originals(instance, Some("right"), 0).unwrap();
    let prepared = PreparedRow::new(&modules, &left, false);
    let originals = [prepared.original()];
    let summary = prepared.check(&originals);
    let error = CheckedRowIndex::new(&summary, &right, 0).err().unwrap();
    validate(&error, prepared.source);
    let foreign = ModuleIdentity::Local {
        instance: "f".repeat(64),
        domain: "App".into(),
    };
    let replaced = [CommonSource {
        owner: &foreign,
        ..prepared.original()
    }];
    let mut changed = prepared.check(&originals);
    changed._authorities.originals = &replaced;
    assert!(CheckedRowIndex::new(&changed, &left, 0).is_err());
    let mut changed = prepared.check(&originals);
    changed._authorities.originals = &[];
    // An already-admitted summary retains its original diagnostic anchor even
    // when a malformed test mutation removes the borrowed authority rows.
    assert!(CheckedRowIndex::new(&changed, &left, 0).is_err());
}
const FULL: &str = "domain App\nalias Scalar to Int\ntype Account has\n  ordinal of Int\nlet minimum be 0\ndef accepted(from number of Scalar) ret Bool =\n  return number > minimum\npublic rule positive for Int =\n  call accepted(from: it)\ndef identity with any T(value of T) ret T =\n  return value\npublic def make() ret Account =\n  return Account {ordinal: 42}\npublic def accepts(from candidate of Scalar) ret Bool =\n  let predicate be function(value of Int) ret Bool =\n    return call accepted(from: value)\n  return call predicate(value: call identity(value: candidate))\n";
#[test]
fn private_helpers_initializers_lambdas_generics_and_checked_types_share_projector() {
    let modules = modules(FULL, FULL);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let originals = schedule
        .originals(schedule.instances().next().unwrap(), Some("left"), 0)
        .unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let rows = [prepared.original()];
    let summary = prepared.check(&rows);
    let index = CheckedRowIndex::new(&summary, &originals, 4096).unwrap();
    assert!(index.functions().any(|f| f.function().lambda));
    assert!(
        index
            .functions()
            .any(|f| f.origin().declaration.kind == SymbolKind::Constant)
    );
    assert!(
        index
            .functions()
            .any(|f| f.origin().declaration.name == ["accepted"])
    );
    let identity = index
        .functions()
        .find(|f| f.origin().declaration.name == ["identity"])
        .unwrap();
    let generic = identity
        .canonical_type(
            &identity.function().signature.result,
            identity.function().span,
            4096,
        )
        .unwrap();
    assert!(matches!(
        generic.value(),
        InlineType::Parameter { ordinal: 0, .. }
    ));
    for f in index.functions() {
        for ty in std::iter::once(&f.function().signature.result)
            .chain(f.function().signature.parameters.iter().map(|(_, ty)| ty))
        {
            let form = f.canonical_type(ty, f.function().span, 4096).unwrap();
            let expected = export::concept_result(
                f.view().checker(),
                ty,
                &f.origin().declaration,
                &f.origin().rigids,
                f.function().span,
            )
            .unwrap();
            assert_eq!(form.value(), &expected);
        }
    }
    let f = index
        .functions()
        .find(|f| f.origin().declaration.name == ["make"])
        .unwrap();
    let types = [
        Ty::Named("Account".into(), vec![]),
        Ty::Function(vec![("value".into(), Ty::Int)], Box::new(Ty::String), 0),
        Ty::Named("$Validated:positive".into(), vec![Ty::Int]),
    ];
    for ty in &types {
        let form = f.canonical_type(ty, f.function().span, 4096).unwrap();
        assert_eq!(
            form.value(),
            &export::concept_result(
                f.checker,
                ty,
                &f.origin().declaration,
                &f.origin().rigids,
                f.function().span
            )
            .unwrap()
        );
    }
}
#[test]
fn body_origin_declaration_and_derivation_mutations_are_rejected() {
    let modules = modules(SIMPLE, SIMPLE);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let originals = schedule
        .originals(schedule.instances().next().unwrap(), Some("left"), 0)
        .unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let rows = [prepared.original()];
    for mutation in 0..6 {
        let mut summary = prepared.check(&rows);
        match mutation {
            0 => summary.checker.functions[0] = None,
            1 => summary.checker.functions[0].as_mut().unwrap().source_origin = None,
            2 => {
                summary.checker.functions[0]
                    .as_mut()
                    .unwrap()
                    .source_origin
                    .as_mut()
                    .unwrap()
                    .declaration
                    .name[0] = "missing".into()
            }
            3 => {
                let f = summary.checker.functions[0].clone();
                summary.checker.functions.push(f);
            }
            4 => {
                summary.checker.functions[0]
                    .as_mut()
                    .unwrap()
                    .source_origin
                    .as_mut()
                    .unwrap()
                    .derivation = SourceDerivation::Lambda { ordinal: 0 }
            }
            _ => summary.checker.functions.clear(),
        }
        let error = CheckedRowIndex::new(&summary, &originals, 4096)
            .err()
            .unwrap();
        validate(&error, prepared.source);
    }
}
#[test]
fn index_and_type_allowances_preserve_exact_peaks_and_temporary_release() {
    let modules = modules(SIMPLE, SIMPLE);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let originals = schedule
        .originals(schedule.instances().next().unwrap(), Some("left"), 0)
        .unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let rows = [prepared.original()];
    let summary = prepared.check(&rows);
    let initial = CheckedRowIndex::new(&summary, &originals, 4096).unwrap();
    let peak = initial.peak_metadata_bytes();
    let Cow::Owned(ordinals) = &initial.functions else {
        panic!("newly admitted index owns its checked ordinals");
    };
    assert_eq!(
        initial.metadata_bytes(),
        size_of::<CheckedRowIndex>() + ordinals.capacity() * size_of::<usize>()
    );
    assert_eq!(
        peak - initial.metadata_bytes(),
        size_of::<Budget>()
            + size_of::<authority::OriginalAuthority>()
            + size_of::<authority::AdmittedFunctions>()
    );
    drop(initial);
    let index = CheckedRowIndex::new(&summary, &originals, MAXIMUM - peak).unwrap();
    let error = CheckedRowIndex::new(&summary, &originals, MAXIMUM - peak + 1)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    validate(&error, prepared.source);
    let f = index.functions().next().unwrap();
    let ty = Ty::Function(
        vec![("value".into(), Ty::Named("List".into(), vec![Ty::Int]))],
        Box::new(Ty::String),
        0,
    );
    let value = f.canonical_type(&ty, f.function().span, 4096).unwrap();
    let peak = value.peak_metadata_bytes();
    let retained = value.metadata_bytes();
    assert!(peak > retained);
    drop(value);
    for _ in 0..3 {
        let value = f
            .canonical_type(&ty, f.function().span, MAXIMUM - peak)
            .unwrap();
        assert_eq!(value.metadata_bytes(), retained);
        assert_eq!(value.peak_metadata_bytes(), peak);
    }
    let error = f
        .canonical_type(&ty, f.function().span, MAXIMUM - peak + 1)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    validate(&error, prepared.source);
}
#[test]
fn unresolved_foreign_generic_and_nested_type_bounds_keep_original_diagnostics() {
    let modules = modules(SIMPLE, SIMPLE);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let originals = schedule
        .originals(schedule.instances().next().unwrap(), Some("left"), 0)
        .unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let rows = [prepared.original()];
    let mut summary = prepared.check(&rows);
    let at = prepared.source.span(0..0).unwrap();
    let variable = summary.checker.solver.fresh(at).unwrap();
    let index = CheckedRowIndex::new(&summary, &originals, 4096).unwrap();
    let f = index.functions().next().unwrap();
    for ty in [variable, Ty::rigid(usize::MAX, "Foreign")] {
        let error = f
            .canonical_type(&ty, f.function().span, 4096)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_METADATA");
        validate(&error, prepared.source);
    }
    let mut ty = Ty::Int;
    for _ in 0..MAX_TYPE_DEPTH {
        ty = Ty::Named("List".into(), vec![ty]);
    }
    let error = f
        .canonical_type(&ty, f.function().span, 4096)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    validate(&error, prepared.source);
}

#[test]
fn removed_rule_and_initializer_bodies_refuse_even_when_remaining_slots_are_complete() {
    let modules = modules(FULL, FULL);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let originals = schedule
        .originals(schedule.instances().next().unwrap(), Some("left"), 0)
        .unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let rows = [prepared.original()];
    for kind in [SymbolKind::Rule, SymbolKind::Constant] {
        let mut summary = prepared.check(&rows);
        let index = summary
            .checker
            .functions
            .iter()
            .position(|function| {
                function
                    .as_ref()
                    .and_then(|f| f.source_origin.as_ref())
                    .is_some_and(|origin| origin.declaration.kind == kind)
            })
            .unwrap();
        summary.checker.functions.remove(index);
        assert!(summary.checker.functions.iter().all(Option::is_some));
        let error = CheckedRowIndex::new(&summary, &originals, 4096)
            .err()
            .unwrap();
        validate(&error, prepared.source);
        assert_eq!(error.code, "E_METADATA");
    }
}
#[test]
fn shallow_canonical_byte_exhaustion_has_typed_limit_evidence() {
    let modules = modules(SIMPLE, SIMPLE);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let originals = schedule
        .originals(schedule.instances().next().unwrap(), Some("left"), 0)
        .unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let rows = [prepared.original()];
    let summary = prepared.check(&rows);
    let index = CheckedRowIndex::new(&summary, &originals, 4096).unwrap();
    let function = index.functions().next().unwrap();
    let ty = Ty::Function(
        (0..512)
            .map(|ordinal| (format!("argument{ordinal}"), Ty::Int))
            .collect(),
        Box::new(Ty::Int),
        0,
    );
    let error = function
        .canonical_type(&ty, function.function().span, 4096)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    assert!(error.message.contains("canonical type bytes"));
    validate(&error, prepared.source);
}
