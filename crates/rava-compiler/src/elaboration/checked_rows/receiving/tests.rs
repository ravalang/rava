use super::*;
use crate::package::local::all_rows::link::{
    LinkedRow,
    tests::{graph, with_owned_row},
};

const CHILD: &str =
    "domain Child\npublic def keep with any T(from value of T) ret T =\n  return value\n";
const PARENT: &str = "domain App\nimport Library.Child as Lib\npublic def answer() ret Int =\n  return call Lib.keep(from: 42)\n";

fn run(text: &str, allowance: Option<usize>) -> Result<(usize, usize), Vec<Diagnostic>> {
    let modules = graph(text, CHILD, None, &[]);
    with_owned_row(&modules, |routes, mut imports, store, extra| {
        let linked = LinkedRow::new(routes, &mut imports, extra).unwrap();
        let before = store.metadata_bytes();
        let baseline = allowance
            .unwrap_or(extra + routes.modules().metadata_bytes() + routes.metadata_bytes());
        let (module, calls) = linked.into_parts();
        let result = check_row_with_imports(
            module,
            calls,
            RowAuthorities {
                originals: routes.plan().sources(),
                graph: None,
                example_imports: None,
            },
            imports,
            baseline,
        );
        assert_eq!(store.metadata_bytes(), before);
        result.map(|row| {
            assert_eq!(row.common().modules().len(), 1);
            assert!(
                row.view()
                    .checker()
                    .functions
                    .iter()
                    .flatten()
                    .all(|function| {
                        routes
                            .plan()
                            .sources()
                            .iter()
                            .any(|source| source.source.slice(function.span).is_ok())
                    })
            );
            (row.metadata_bytes(), row.peak_metadata_bytes())
        })
    })
}

#[test]
fn complete_receiving_row_checks_local_sources_and_freezes_imported_families() {
    let (retained, peak) = run(PARENT, None).unwrap();
    assert!(retained > 0 && peak >= retained);
}

#[test]
fn complete_receiving_row_admits_exact_peak_and_rejects_one_byte_short() {
    let (_, peak) = run(PARENT, None).unwrap();
    run(PARENT, Some(MAXIMUM - peak)).unwrap();
    let errors = run(PARENT, Some(MAXIMUM - peak + 1)).unwrap_err();
    assert_eq!(errors[0].code, "E_LIMIT");
    errors[0].explanation.as_ref().unwrap().validate().unwrap();
}

#[test]
fn receiving_failure_keeps_original_local_source_and_completed_child_intact() {
    let text = PARENT.replace("from: 42", "from: true");
    let errors = run(&text, None).unwrap_err();
    assert_eq!(errors[0].code, "E_TYPE");
    assert!(errors[0].labels.iter().any(|label| label.primary));
    errors[0].explanation.as_ref().unwrap().validate().unwrap();
}
