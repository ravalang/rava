use super::*;
use crate::configuration_fixture;
use crate::package::Package;
use rava_source::{SourceLimit, SourceStore};
use std::sync::Arc;
fn package(text: &str) -> Package {
    let source = SourceStore::default()
        .add(
            "/retained/common.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let domain = ast::parse(&source).unwrap().domain;
    Package::from_immutable_standalone(
        source,
        domain.as_deref(),
        vec![],
        Arc::new(configuration_fixture::configuration(crate::package::hash)),
        0,
    )
    .unwrap()
}
fn checked(text: &str) -> CommonContracts {
    checked_package(package(text), true)
}
fn checked_package(package: Package, complete: bool) -> CommonContracts {
    let (module, calls) = package.linked_with_standard(complete, None).unwrap();
    let originals = package
        .modules
        .iter()
        .map(|(owner, unit)| CommonSource {
            owner,
            source: &unit.source,
            declarations: &unit.ast,
        })
        .collect::<Vec<_>>();
    let baseline = package.metadata_bytes()
        + calls.source_ownership().unwrap().unwrap().metadata_bytes()
        + calls
            .linked_symbols
            .as_ref()
            .map_or(0, |s| s.metadata_bytes())
        + calls
            .presentation
            .as_ref()
            .map_or(0, |p| p.metadata_bytes());
    check_common_contracts(module, &calls, &originals, baseline)
        .unwrap_or_else(|e| panic!("{e:#?}"))
}
fn only(c: &CommonContracts) -> &CommonModuleContract {
    assert_eq!(c.modules.len(), 1);
    &c.modules[0]
}
fn compare(left: &CommonContracts, right: &CommonContracts) -> Result<(), Diagnostic> {
    left.compare_module(
        right,
        only(left).owner(),
        CommonRows {
            expected: Some("macos"),
            observed: Some("linux"),
        },
        32 * 1024,
    )
}
const BASE: &str = "domain App\npublic def answer() ret Int =\n  return 42\n";
#[test]
fn body_and_coordinate_changes_preserve_common_contracts() {
    let a = checked(BASE);
    let b = checked(
        "domain App\n\n# implementation comment\npublic def answer() ret Int =\n  return 6 times 7\n",
    );
    assert_eq!(only(&a).canonical_bytes(), only(&b).canonical_bytes());
    assert_eq!(only(&a).digest(), only(&b).digest());
    compare(&a, &b).unwrap();
}
#[test]
fn inferred_constant_types_and_public_visibility_are_contracts() {
    // The current surface grammar keeps constants private. Exercise the internal
    // exported-constant contract through the existing AST visibility marker.
    let exported = |text: &str| {
        let mut p = package(text);
        let mut units = std::mem::take(&mut p.modules).into_units();
        units[0].ast.public.insert("value:answer".into());
        p.modules = crate::package::ModuleTable::from_admitted_units(units);
        checked_package(p, false)
    };
    let a = exported("domain App\nlet answer be 42\n");
    let b = exported("domain App\nlet answer be 7\n");
    compare(&a, &b).unwrap();
    let c = exported("domain App\nlet answer be true\n");
    assert_eq!(compare(&a, &c).unwrap_err().code, "E_INTERFACE");
    let d = checked("domain App\nlet answer be 42\n");
    assert_eq!(compare(&a, &d).unwrap_err().code, "E_INTERFACE");
}
#[test]
fn private_unreachable_nominals_and_reachable_aliases_are_compared() {
    let a = checked("domain App\ntype Secret has\n  value of Int\n");
    let b = checked("domain App\ntype Secret has\n  value of String\n");
    assert!(compare(&a, &b).is_err());
    let c = checked("domain App\nalias Hidden to Int\ntype Secret has\n  value of Hidden\n");
    let d = checked("domain App\nalias Hidden to String\ntype Secret has\n  value of Hidden\n");
    assert!(compare(&c, &d).is_err());
    let e = checked("domain App\nalias Hidden to Int\n");
    let f = checked("domain App\nalias Hidden to String\n");
    compare(&e, &f).unwrap();
}
#[test]
fn mismatch_retains_both_original_spans_and_registered_evidence() {
    let a = checked(BASE);
    let b = checked("domain App\n\npublic def answer() ret Bool =\n  return true\n");
    let error = compare(&a, &b).unwrap_err();
    assert_eq!(error.code, "E_INTERFACE");
    assert_eq!(error.rule, Some("R065"));
    assert_eq!(
        error.explanation.as_ref().unwrap().reason,
        rava_source::diagnostic::Reason::PackageInterfaceMismatch
    );
    assert_eq!(error.labels.len(), 2);
    assert!(error.labels[0].primary);
    assert!(!error.labels[1].primary);
    assert_eq!(error.labels[0].span, only(&b).entries[0].span);
    assert_eq!(error.labels[1].span, only(&a).entries[0].span);
    assert!(error.message.contains("result"), "{error:#?}");
    assert!(error.message.contains("macos"));
    assert_eq!(
        a.compare_module(
            &b,
            only(&a).owner(),
            CommonRows {
                expected: None,
                observed: None
            },
            32 * 1024 - 1
        )
        .unwrap_err()
        .code,
        "E_LIMIT"
    );
}
#[test]
fn exact_metadata_allowance_and_owner_snapshot_refusals() {
    let p = package(BASE);
    let (module, calls) = p.linked_with_standard(true, None).unwrap();
    let (owner, unit) = p.modules.iter().next().unwrap();
    let rows = [CommonSource {
        owner,
        source: &unit.source,
        declarations: &unit.ast,
    }];
    let full = check_common_contracts(module.clone(), &calls, &rows, 4096).unwrap();
    assert!(full.metadata_bytes() > 0);
    assert!(full.peak_metadata_bytes() > full.metadata_bytes());
    let exact = MAXIMUM - full.peak_metadata_bytes();
    check_common_contracts(module.clone(), &calls, &rows, exact).unwrap();
    assert_eq!(
        check_common_contracts(module.clone(), &calls, &rows, exact + 1)
            .err()
            .unwrap()[0]
            .code,
        "E_LIMIT"
    );
    let foreign = ModuleIdentity::Standalone {
        domain: Some("Foreign".into()),
    };
    let wrong = [CommonSource {
        owner: &foreign,
        source: &unit.source,
        declarations: &unit.ast,
    }];
    assert!(check_common_contracts(module.clone(), &calls, &wrong, 4096).is_err());
    let duplicate = [
        CommonSource {
            owner,
            source: &unit.source,
            declarations: &unit.ast,
        },
        CommonSource {
            owner,
            source: &unit.source,
            declarations: &unit.ast,
        },
    ];
    assert!(check_common_contracts(module.clone(), &calls, &duplicate, 4096).is_err());
    let forged = SourceStore::default()
        .add("/foreign.rava", BASE.as_bytes(), SourceLimit::default())
        .unwrap();
    let wrong = [CommonSource {
        owner,
        source: &forged,
        declarations: &unit.ast,
    }];
    assert!(check_common_contracts(module, &calls, &wrong, 4096).is_err());
}
#[test]
fn semantic_failures_reach_the_existing_frontend() {
    for text in [
        "domain App\npublic def answer() ret Bool =\n  return 42\n",
        "domain App\npublic def answer() ret Int =\n  return unknown\n",
    ] {
        let p = package(text);
        let (module, calls) = p.linked_with_standard(true, None).unwrap();
        let rows = p
            .modules
            .iter()
            .map(|(owner, u)| CommonSource {
                owner,
                source: &u.source,
                declarations: &u.ast,
            })
            .collect::<Vec<_>>();
        assert!(check_common_contracts(module, &calls, &rows, 4096).is_err());
    }
}

#[test]
fn labels_effects_constraints_and_private_nominal_policies_are_compared() {
    let simple = "domain App\npublic def echo(from value of Int) ret Int =\n  return value\n";
    let first = checked(simple);
    for changed in [
        simple.replace("from value", "with value"),
        simple.replace("ret Int =", "ret Int requires [Console] ="),
    ] {
        assert!(compare(&first, &checked(&changed)).is_err());
    }
    let generic = "domain App\npublic def echo with any T(from value of T) ret T where T supports equality =\n  return value\n";
    assert!(
        compare(
            &checked(generic),
            &checked(&generic.replace("supports equality", "supports order"))
        )
        .is_err()
    );
    let ordinary = "domain App\npublic type Account has\n  balance of Int\n";
    let private = ordinary.replace("  balance", "  private balance");
    for changed in [
        ordinary.replace("public type", "public closed type"),
        private,
    ] {
        assert!(compare(&checked(ordinary), &checked(&changed)).is_err());
    }
    let variant = "domain App\ntype Choice is either\n  First with Int\n  or Second\n";
    let reordered = "domain App\ntype Choice is either\n  Second\n  or First with Int\n";
    assert!(compare(&checked(variant), &checked(reordered)).is_err());
    assert!(
        compare(
            &checked(BASE),
            &checked(&format!(
                "{BASE}{}",
                variant.strip_prefix("domain App\n").unwrap()
            ))
        )
        .is_err()
    );
}
#[test]
fn checked_rule_dependencies_include_helpers_constants_and_rule_only_aliases() {
    let text = "domain App\nalias Scalar to Int\nalias Bound to Int\nlet minimum be 0\ndef accepted(from number of Bound) ret Bool =\n  return number > minimum\npublic rule positive for Int =\n  call accepted(from: it)\n";
    let a = checked(text);
    let value: Value = serde_json::from_slice(only(&a).canonical_bytes()).unwrap();
    assert!(value["reachable_aliases"].as_array().unwrap().is_empty());
    for changed in [
        text.replace("minimum be 0", "minimum be 1"),
        text.replace("number > minimum", "number >= minimum"),
        text.replace("alias Bound to Int", "alias Bound to Scalar"),
    ] {
        assert!(compare(&a, &checked(&changed)).is_err());
    }
}
#[test]
fn narrative_declarations_and_comparison_selection_are_contracts() {
    let text = "domain App\npublic type Team has\n  people of List of Int\npublic noun team names Team\ndef selected(from team of Team) ret List of Int =\n  return team.people\npublic members people of Team use selected\npublic A valid team must have at least 2 people\n";
    let result = checked(text);
    let value: Value = serde_json::from_slice(only(&result).canonical_bytes()).unwrap();
    let kinds = value["public"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["identity"]["kind"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(kinds.contains(&"noun"));
    assert!(kinds.contains(&"members"));
    assert!(kinds.contains(&"rule"));
    assert!(compare(&result, &checked(&text.replace("public noun", "noun"))).is_err());
    let ordered = "domain App\npublic closed type Token has\n  code of Int\n  supports order using function key\ndef key(from token of Token) ret Int =\n  return token.code\ndef other key(from token of Token) ret Int =\n  return token.code\n";
    for changed in [
        ordered.replace("supports order", "supports equality"),
        ordered.replace("using function key", "using function other key"),
    ] {
        assert!(compare(&checked(ordered), &checked(&changed)).is_err());
    }
}

#[test]
fn linked_input_preserves_every_original_declaration_and_name_span() {
    let p = package(
        "domain App\ntype Hidden has\n  value of Int\npublic def answer() ret Int =\n  return 42\n",
    );
    let (module, calls) = p.linked_with_standard(true, None).unwrap();
    let rows = p
        .modules
        .iter()
        .map(|(owner, u)| CommonSource {
            owner,
            source: &u.source,
            declarations: &u.ast,
        })
        .collect::<Vec<_>>();
    for mutation in 0..3 {
        let mut changed = module.clone();
        match mutation {
            0 => changed.functions.clear(),
            1 => changed.records.clear(),
            _ => changed.functions[0].name_span = changed.records[0].name_span,
        }
        let errors = check_common_contracts(changed, &calls, &rows, 4096)
            .err()
            .expect("incomplete linked input");
        assert_eq!(errors[0].code, "E_METADATA");
        assert!(errors[0].message.contains("every original declaration"));
    }
}
