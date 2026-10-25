use super::super::{test_support::*, *};
use crate::package::local::all_rows::schedule::RowSchedule;

const SOURCE: &str = "domain App\ntype Team has\n  ids of List of Int\nalias Roster to Team\nalias RosterAlias to Roster\ndef entries(from team of Team) ret List of Int =\n  return team.ids\nnoun team names Roster\nmembers entries of Roster use entries\npublic def answer() ret Int =\n  return 42\n";

#[test]
fn frozen_headers_keep_resolved_aliases_nouns_members_and_original_spans() {
    let modules = modules(SOURCE, SOURCE);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    let originals = schedule.originals(instance, Some("left"), 0).unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let sources = [prepared.original()];
    let summary = prepared.check(&sources);
    let checker = summary.view().checker();
    let headers = &checker.checked_headers;
    assert_eq!(headers.aliases["Roster"], Ty::named("Team", vec![]));
    assert_eq!(headers.aliases["RosterAlias"], Ty::named("Team", vec![]));
    let noun = &headers.nouns[&(prepared.source.file(), "team".into())];
    assert_eq!(noun.subject, Ty::named("Team", vec![]));
    assert_eq!(noun.name_span, prepared.module.nouns[0].name_span);
    assert_eq!(noun.declaration_span, prepared.module.nouns[0].span);
    let member = &headers.members[&(prepared.source.file(), "entries".into())];
    assert_eq!(member.subject, noun.subject);
    assert_eq!(member.declaration_span, prepared.module.members[0].span);
    assert_eq!(member.name_span, prepared.module.members[0].name_span);
    assert_eq!(checker.names["entries"], member.function());
    assert_eq!(
        checker
            .solver
            .resolve_checked(&member.signature().result, member.name_span)
            .unwrap(),
        Ty::list(Ty::Int)
    );
    assert_eq!(member.signature().parameters[0].0, "from");
    assert!(checker.module.checking().is_err());
}

#[test]
fn failed_source_headers_have_no_successful_retained_entry() {
    let source = snapshot(
        "headers.rava",
        "alias Bad to Missing\ntype Team has\n  id of Int\nnoun team names Int\nmembers entries of Team use missing\ndef main() ret Int =\n  return 0\n",
    );
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::with_options(&module, true, None).unwrap();
    let _ = checker.check_all();
    assert!(!checker.diagnostics.is_empty());
    assert!(!checker.checked_headers.aliases.contains_key("Bad"));
    assert!(checker.checked_headers.nouns.is_empty());
    assert!(checker.checked_headers.members.is_empty());
}

#[test]
fn retained_header_storage_preserves_exact_and_short_shared_allowance() {
    let modules = modules(SOURCE, SOURCE);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    let originals = schedule.originals(instance, Some("left"), 0).unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let sources = [prepared.original()];
    let check = |retained| {
        check_complete_row(
            prepared.module.clone(),
            prepared.calls.clone(),
            RowAuthorities {
                originals: &sources,
                graph: None,
                example_imports: None,
            },
            retained,
        )
    };
    let original = check(4096).unwrap();
    let exact = MAXIMUM - original.peak_metadata_bytes();
    for _ in 0..2 {
        let repeated = check(exact).unwrap();
        assert_eq!(repeated.metadata_bytes(), original.metadata_bytes());
        let error = check(exact + 1).err().unwrap().remove(0);
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, prepared.source);
    }
}
