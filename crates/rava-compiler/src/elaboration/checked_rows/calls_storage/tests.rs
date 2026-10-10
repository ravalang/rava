use super::*;
use rava_source::{SourceLimit, SourceStore, identity::SymbolKind};
use std::sync::Arc;

fn span() -> rava_source::Span {
    SourceStore::default()
        .add("row.rava", b"value", SourceLimit::default())
        .unwrap()
        .span(0..5)
        .unwrap()
}
fn text(value: &str, capacity: usize) -> String {
    let mut result = String::with_capacity(capacity);
    result.push_str(value);
    result
}
#[test]
fn canonical_keys_count_all_module_origins_and_spare_name_capacity() {
    let modules = [
        (
            ModuleIdentity::Project {
                domain: text("A", 37),
            },
            37,
        ),
        (
            ModuleIdentity::Local {
                instance: text("a", 71),
                domain: text("A", 43),
            },
            114,
        ),
        (
            ModuleIdentity::Published {
                instance: text("a", 83),
                domain: text("A", 47),
            },
            130,
        ),
        (
            ModuleIdentity::Standalone {
                domain: Some(text("A", 53)),
            },
            53,
        ),
        (ModuleIdentity::Standalone { domain: None }, 0),
        (
            ModuleIdentity::Core {
                catalog_digest: text("a", 97),
            },
            97,
        ),
        (
            ModuleIdentity::Standard {
                bundle_digest: text("a", 101),
                domain: text("A", 59),
            },
            160,
        ),
    ];
    for (module, owned) in modules {
        let mut name = Vec::with_capacity(9);
        name.push(text("amount", 113));
        let expected = owned + name.capacity() * size_of::<String>() + name[0].capacity();
        let key = SymbolKey {
            module,
            kind: SymbolKind::Field,
            name,
        };
        let mut exact = RetainedSize::new(expected, span(), &|_| false);
        add_key(&key, &mut exact).unwrap();
        assert_eq!(exact.bytes(), expected);
        let mut short = RetainedSize::new(expected - 1, span(), &|_| false);
        assert_eq!(add_key(&key, &mut short).unwrap_err().code, "E_LIMIT");
    }
}
#[test]
fn intrinsic_provenance_and_unused_entry_capacity_are_owned() {
    let intrinsic = StandardIntrinsic {
        operation: rava_core::CollectionOp::UppercaseString,
        bundle_digest: text("bundle", 79),
        source_digest: text("source", 83),
        domain: text("Rava.String", 89),
    };
    let expected = intrinsic.bundle_digest.capacity()
        + intrinsic.source_digest.capacity()
        + intrinsic.domain.capacity();
    let mut entries = Vec::with_capacity(17);
    entries.push((span(), intrinsic));
    let calls = Calls {
        entries,
        ..Calls::default()
    };
    let mut baseline = RetainedSize::new(1 << 20, span(), &|_| false);
    add_calls(&Calls::default(), &mut baseline, &|_| Ok(())).unwrap();
    let expected = expected
        + baseline.bytes()
        + calls.entries.capacity() * size_of::<(rava_source::Span, StandardIntrinsic)>();
    let mut exact = RetainedSize::new(expected, span(), &|_| false);
    add_calls(&calls, &mut exact, &|_| Ok(())).unwrap();
    assert_eq!(exact.bytes(), expected);
    let mut short = RetainedSize::new(expected - 1, span(), &|_| false);
    assert_eq!(
        add_calls(&calls, &mut short, &|_| Ok(())).unwrap_err().code,
        "E_LIMIT"
    );
}
#[test]
fn shared_link_table_receipt_includes_its_arc_once() {
    use crate::package::local::LinkedSymbols;
    let at = span();
    let source = SourceStore::default()
        .add(
            "linked.rava",
            b"def answer() ret Int =\n  return 42\n",
            SourceLimit::default(),
        )
        .unwrap();
    let module = rava_syntax::parse(&source).unwrap();
    let rows = vec![crate::source_ownership::collect(
        source,
        &module,
        ModuleIdentity::Standalone { domain: None },
    )];
    let symbols = Arc::new(LinkedSymbols::from_sources(&rows, 0, Some(at)).unwrap());
    let calls = Calls {
        linked_symbols: Some(symbols.clone()),
        ..Calls::default()
    };
    let mut baseline = RetainedSize::new(1 << 20, at, &|_| false);
    add_calls(&Calls::default(), &mut baseline, &|_| Ok(())).unwrap();
    let mut measured = RetainedSize::new(1 << 20, at, &|_| false);
    add_calls(&calls, &mut measured, &|_| Ok(())).unwrap();
    assert_eq!(
        measured.bytes(),
        baseline.bytes() + symbols.metadata_bytes()
    );
    let before = measured.bytes();
    measured
        .shared_receipt(&symbols, symbols.metadata_bytes() - 2 * size_of::<usize>())
        .unwrap();
    assert_eq!(measured.bytes(), before);
    let mut exact = RetainedSize::new(measured.peak_bytes(), at, &|_| false);
    add_calls(&calls, &mut exact, &|_| Ok(())).unwrap();
    let mut short = RetainedSize::new(measured.peak_bytes() - 1, at, &|_| false);
    assert!(add_calls(&calls, &mut short, &|_| Ok(())).is_err());
}

#[test]
fn frozen_local_wrappers_retain_their_exact_charge_and_imported_owners_stay_borrowed() {
    use super::super::test_support::{PreparedRow, SIMPLE, modules};
    use crate::package::interface::common::CommonSource;
    use crate::package::local::all_rows::schedule::RowSchedule;
    let modules = modules(SIMPLE, SIMPLE);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let originals = schedule
        .originals(schedule.instances().next().unwrap(), Some("left"), 0)
        .unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let source = prepared.original();
    let at = source.source.span(0..0).unwrap();
    let charge = size_of::<rava_source::SourceSnapshot>() + 2 * size_of::<usize>();
    let mut exact = RetainedSize::new(charge, at, &|_| false);
    add_original_wrappers(&prepared.calls, &[prepared.original()], &mut exact).unwrap();
    assert_eq!(exact.bytes(), charge);
    let mut short = RetainedSize::new(charge - 1, at, &|_| false);
    assert!(add_original_wrappers(&prepared.calls, &[prepared.original()], &mut short).is_err());
    let table = prepared.calls.source_ownership().unwrap().unwrap();
    let snapshot = table
        .snapshot(source.source.file(), source.source.revision())
        .unwrap();
    assert!(std::ptr::eq(snapshot.text(), source.source.text()));
    let already_shared = [CommonSource {
        source: snapshot,
        ..prepared.original()
    }];
    let mut shared = RetainedSize::new(0, at, &|_| false);
    add_original_wrappers(&prepared.calls, &already_shared, &mut shared).unwrap();
    assert_eq!(shared.bytes(), 0);
    // An imported module is absent from the receiving row's own source list.
    add_original_wrappers(&prepared.calls, &[], &mut shared).unwrap();
    assert_eq!(shared.bytes(), 0);
}
