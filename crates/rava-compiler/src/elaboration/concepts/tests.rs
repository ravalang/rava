use super::*;
use crate::package::Package;
use rava_source::{SourceLimit, SourceStore};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

fn checked(text: &str, inspect: impl FnOnce(&Checker<'_>)) -> Result<(), Diagnostic> {
    let source = SourceStore::default()
        .add("concept.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    ast::parse(&source).map_err(|errors| errors.into_iter().next().expect("parse diagnostic"))?;
    let package =
        Package::standalone_with_context(source, &crate::standard::StandardContext::capture())
            .unwrap();
    check_package(&package, inspect)
}
fn check_package(package: &Package, inspect: impl FnOnce(&Checker<'_>)) -> Result<(), Diagnostic> {
    let (module, calls) = package.linked_with_standard(true, None)?;
    let mut checker = Checker::with_standard(&module, false, None, &calls)?;
    checker.check_all()?;
    inspect(&checker);
    Ok(())
}
fn passes(text: &str) {
    assert!(
        checked(text, |_| {}).is_ok(),
        "{:?}",
        checked(text, |_| {}).err()
    );
}
fn fails(text: &str, code: &str) -> Diagnostic {
    let error = checked(text, |_| {}).unwrap_err();
    assert_eq!(error.code, code, "{error:?}");
    error
}

struct Fixture(PathBuf);
impl Fixture {
    fn new(model: &str, app: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rava-concept-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("rava.toml"), "[project]\nname='concept'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nModel='model.rava'\nApp='app.rava'\n").unwrap();
        fs::write(path.join("model.rava"), model).unwrap();
        fs::write(path.join("app.rava"), app).unwrap();
        Self(path)
    }
    fn check(&self) -> Result<(), Diagnostic> {
        let package = Package::load(&self.0.join("rava.toml")).unwrap();
        check_package(&package, |_| {})
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn closed_records_and_variants_allow_owner_construction_and_observation() {
    passes(
        "public closed type Box with any T has\n  value of T\nclosed type Choice is either\n  Yes with Box of (Int)\n  or No\ndef main() ret Int =\n  let box be Box {value: 42}\n  let choice be Choice.Yes with box\n  return when choice\n    is Choice.Yes with value then\n      yield value's value\n    is Choice.No then\n      yield 0\n",
    );
}

#[test]
fn consumer_access_matrix_respects_closed_record_and_generic_alias() {
    let model = "domain Model\npublic closed type Box with any T has\n  value of T\npublic alias IntBox to Box of (Int)\npublic def make() ret IntBox =\n  return Box {value: 42}\npublic def read(from box of IntBox) ret Int =\n  return box.value\n";
    for expression in [
        "M.IntBox {value: 4}.value",
        "box.value",
        "box's value",
        "when box\n    has fields (value as amount) then\n      yield amount",
    ] {
        let app = format!(
            "domain App\nimport Model as M\ndef main() ret Int =\n  let box be call M.make()\n  return {expression}\n"
        );
        let error = Fixture::new(model, &app).check().unwrap_err();
        assert_eq!(error.code, "E_PRIVATE", "{expression}: {error:?}");
    }
    let app = "domain App\nimport Model as M\ndef main() ret Int =\n  return call M.read(from: call M.make())\n";
    assert!(Fixture::new(model, app).check().is_ok());
}

#[test]
fn record_access_refusal_precedes_supplied_field_diagnostics() {
    let model = "domain Model\npublic closed type Account has\n  value of Int\npublic def make() ret Account =\n  return Account {value: 42}\n";
    for fields in [
        "extra: missing",
        "value: missing",
        "value: 1, value: missing",
    ] {
        let expression = format!("M.Account {{{fields}}}");
        let app = format!(
            "domain App\nimport Model as M\ndef main() ret Int =\n  let account be {expression}\n  return 0\n"
        );
        let error = Fixture::new(model, &app).check().unwrap_err();
        assert_eq!(error.code, "E_PRIVATE", "{fields}: {error:?}");
        let primary = error.labels.iter().find(|label| label.primary).unwrap();
        let start = app.find(&expression).unwrap();
        assert_eq!(primary.span.range(), start..start + expression.len());
    }
}

#[test]
fn private_ordinary_members_allow_public_observation_but_block_all_consumer_braces() {
    let model = "domain Model\npublic type Account has\n  name of String\n  and private secret of Int\npublic def make() ret Account =\n  return Account {name: \"Ana\", secret: 7}\n";
    for expression in [
        "M.Account {name: \"Ana\", secret: 8}",
        "M.Account {name: \"Ana\"}",
    ] {
        let app = format!(
            "domain App\nimport Model as M\ndef main() ret Int =\n  let value be {expression}\n  return 0\n"
        );
        assert_eq!(
            Fixture::new(model, &app).check().unwrap_err().code,
            "E_PRIVATE"
        );
    }
    let app = "domain App\nimport Model as M\ndef main() ret String =\n  let account be call M.make()\n  return account.name\n";
    assert!(Fixture::new(model, app).check().is_ok());
    let error = Fixture::new(
        model,
        &app.replace("ret String", "ret Int")
            .replace("account.name", "account.secret"),
    )
    .check()
    .unwrap_err();
    assert_eq!(error.code, "E_PRIVATE");
}

#[test]
fn private_variant_alias_cannot_confer_construction_or_case_access() {
    let model = "domain Model\ntype Secret is either\n  Hidden with Int\n  or Empty\npublic alias Public to Secret\npublic def make() ret Public =\n  return Secret.Hidden with 42\n";
    for body in [
        "return M.Public.Hidden with 1",
        "return when value\n    is M.Public.Hidden with n then\n      yield n\n    otherwise\n      yield 0",
    ] {
        let result = if body.starts_with("return when") {
            "Int"
        } else {
            "M.Public"
        };
        let app = format!(
            "domain App\nimport Model as M\ndef main() ret {result} =\n  let value be call M.make()\n  {body}\n"
        );
        assert_eq!(
            Fixture::new(model, &app).check().unwrap_err().code,
            "E_PRIVATE"
        );
    }
}

#[test]
fn external_comparison_aliases_share_canonical_duplicate_identity() {
    let source = "closed type Day has\n  ordinal of Int\nalias Date to Day\nfor Day\n  supports order using function day key\nDate supports equality using function day key\ndef day key(from day of Day) ret Int =\n  return day.ordinal\n";
    let error = fails(source, "E_TYPE");
    assert!(error.message.contains("already has a comparison selection"));
    assert_eq!(error.labels.len(), 2);
    for label in &error.labels {
        assert!(source[label.span.range()].contains("supports"));
    }
}

#[test]
fn all_placements_and_private_forward_keys_share_checked_selection() {
    for clause in [
        "  supports order using function day key\n",
        "Day supports order using function day key\n",
        "for Day\n  supports order using function day key\n",
    ] {
        let source = format!(
            "public closed type Day has\n  ordinal of Int\n{clause}def day key(from day of Day) ret Int =\n  return day's ordinal\ndef before(left of Day, right of Day) ret Bool =\n  return left < right\n"
        );
        checked(&source, |checker| {
            let concept = &checker.concepts["Day"];
            let CheckedComparison::Selected(key) = &concept.comparison else {
                panic!()
            };
            assert_eq!(key.function.kind, SymbolKind::Function);
            assert_eq!(key.function.name, ["day key"]);
            assert_eq!(key.capability, ast::ComparisonCapability::Order);
            assert_eq!(key.result, Ty::Int);
        })
        .unwrap();
    }
}

#[test]
fn generic_key_bijection_accepts_permutations_and_phantom_parameters() {
    let source = "closed type Box with any A, B has\n  value of A\n  supports equality using function box key\ndef box key with any Y, X(from box of Box of (X, Y)) ret X where X supports equality =\n  return box.value\ndef main() ret Bool =\n  let a as Box of (Int, Function () ret (Int) requires []) be Box {value: 1}\n  return a is a\n";
    checked(source, |checker| {
        let concept = &checker.concepts["Box"];
        let CheckedComparison::Selected(key) = &concept.comparison else {
            panic!()
        };
        assert_eq!(key.generic_to_owner, [1, 0]);
        assert_eq!(concept.comparison_safe.arguments, BTreeSet::from([0]));
        assert!(!concept.comparison_safe.impossible);
    })
    .unwrap();
}

#[test]
fn key_signature_rejects_nonbijective_and_effectful_or_missing_bindings() {
    let prefix = "closed type Box with any A, B has\n  value of A\n  supports equality using function box key\n";
    for signature in [
        "with any T(from box of Box of (T, T)) ret Int",
        "with any T(from box of Box of (Int, T)) ret Int",
        "with any T, U(from box of Box of (List of T, U)) ret Int",
        "with any T, U, V(from box of Box of (T, U)) ret Int",
        "with any T, U(from box of Box of (T, U), extra of Int) ret Int",
    ] {
        fails(
            &format!("{prefix}def box key {signature} =\n  return 0\n"),
            "E_TYPE",
        );
    }
    fails(
        "closed type Day has\n  ordinal of Int\n  supports order using function day key\ndef day key(from day of Day) ret Int requires [State] =\n  return day.ordinal\n",
        "E_EFFECT",
    );
    fails(
        "closed type Day has\n  ordinal of Int\n  supports equality using function day kay\ndef day key(from day of Day) ret Int =\n  return day.ordinal\n",
        "E_SCOPE",
    );
}

#[test]
fn applied_alias_and_ordinary_comparison_targets_reject() {
    fails(
        "type Day has\n  ordinal of Int\nDay supports order using function day key\ndef day key(from day of Day) ret Int =\n  return day.ordinal\n",
        "E_TYPE",
    );
    fails(
        "closed type Box with any T has\n  value of T\nalias IntBox to Box of (Int)\nIntBox supports equality using function box key\ndef box key(from box of IntBox) ret Int =\n  return box.value\n",
        "E_TYPE",
    );
}

#[test]
fn generic_key_result_requires_the_written_bound() {
    let source = "closed type Box with any T has\n  value of T\n  supports equality using function box key\ndef box key with any V(from box of Box of (V)) ret V =\n  return box.value\n";
    fails(source, "E_TYPE");
    passes(&source.replace("ret V =", "ret V where V supports equality ="));
}

#[test]
fn comparison_bounds_do_not_restrict_construction() {
    passes(
        "closed type Hidden has\n  value of Int\nclosed type Box with any T has\n  value of T\n  supports equality using function box key\ndef box key with any T(from box of Box of (T)) ret T where T supports equality =\n  return box.value\ndef main() ret Int =\n  let box be Box {value: Hidden {value: 1}}\n  return box.value.value\n",
    );
}

#[test]
fn selected_cycles_reject_direct_mutual_and_structural_wrapper_paths() {
    for source in [
        "closed type A has\n  value of Int\n  supports equality using function key\ndef key(from a of A) ret A =\n  return a\n",
        "closed type A has\n  value of Int\n  supports equality using function a key\nclosed type B has\n  value of Int\n  supports equality using function b key\ndef a key(from a of A) ret B =\n  return B {value: a.value}\ndef b key(from b of B) ret A =\n  return A {value: b.value}\n",
        "type R has\n  value of A\nclosed type A has\n  value of Int\n  supports equality using function key\ndef key(from a of A) ret R =\n  return R {value: a}\n",
        "closed type A has\n  value of Int\n  supports equality using function key\ndef key(from a of A) ret List of A =\n  return [a]\n",
    ] {
        let error = fails(source, "E_TYPE");
        assert!(error.message.contains("depends on itself"), "{error:?}");
    }
}

#[test]
fn bound_only_substitution_cycle_rejects_from_ordinary_entry() {
    let source = "closed type Box with any T has\n  value of T\n  supports equality using function key\ndef key with any T(from box of Box of (T)) ret Int where T supports equality =\n  return 0\ntype R has\n  value of Option of Box of (R)\ndef same(left of R, right of R) ret Bool =\n  return left is right\n";
    let error = fails(source, "E_TYPE");
    assert!(error.message.contains("depends on itself"));
    assert!(
        error
            .labels
            .iter()
            .any(|label| label.primary && source[label.span.range()].contains("left is right"))
    );
}

#[test]
fn purely_structural_recursion_and_finite_nested_selected_types_pass() {
    passes(
        "type Tree is either\n  Leaf with Int\n  or Branch with List of Tree\ndef same(left of Tree, right of Tree) ret Bool =\n  return left is right\n",
    );
    passes(
        "closed type Box with any T has\n  value of T\n  supports equality using function key\ndef key with any T(from box of Box of (T)) ret T where T supports equality =\n  return box.value\ndef main() ret Bool =\n  let box be Box {value: Box {value: 7}}\n  return box is box\n",
    );
}

#[test]
fn ignored_immutable_member_is_safe_without_equality() {
    passes(
        "closed type Hidden has\n  value of Int\nclosed type Box with any T has\n  ignored of T\n  supports equality using function key\ndef key with any T(from box of Box of (T)) ret Int =\n  return 0\ndef main() ret Bool =\n  let box be Box {ignored: Hidden {value: 1}}\n  return box is box\n",
    );
}

#[test]
fn selected_comparison_cannot_hide_mutable_affine_or_function_storage() {
    for ty in [
        "Cell of (Int)",
        "Stream of (Int, String)",
        "Function () ret (Int) requires []",
    ] {
        let source = format!(
            "closed type Hidden has\n  value of {ty}\n  supports equality using function key\ndef key(from value of Hidden) ret Int =\n  return 0\n"
        );
        fails(&source, "E_TYPE");
    }
}

#[test]
fn implicit_generic_comparison_safety_reaches_actual_call_arguments() {
    let prefix = "closed type Box with any T has\n  value of T\n  supports equality using function key\ndef key with any T(from box of Box of (T)) ret Int =\n  return 0\ndef same with any T(left of Box of (T), right of Box of (T)) ret Bool =\n  return left is right\ndef through with any V(value of Box of (V)) ret Bool =\n  return call same(left: value, right: value)\n";
    passes(&format!(
        "{prefix}def main() ret Bool =\n  return call through(value: Box {{value: 7}})\n"
    ));
    let source = format!(
        "{prefix}def one() ret Int =\n  return 1\ndef main() ret Bool =\n  return call through(value: Box {{value: function one}})\n"
    );
    let error = fails(&source, "E_TYPE");
    assert!(
        error
            .message
            .contains("contains mutable, affine or function storage"),
        "{error:?}"
    );
}

#[test]
fn closed_types_without_selections_have_no_implicit_equality_or_enum_order() {
    fails(
        "closed type Day has\n  value of Int\ndef same(left of Day, right of Day) ret Bool =\n  return left is right\n",
        "E_TYPE",
    );
    fails(
        "closed type Day is either\n  First\n  or Last\ndef before(left of Day, right of Day) ret Bool =\n  return left < right\n",
        "E_TYPE",
    );
}

#[test]
fn owner_raw_values_cannot_fill_validated_fields() {
    fails(
        "rule positive for Int =\n  it > 0\nclosed type Amount has\n  value of Validated of Int by positive\ndef main() ret Int =\n  let amount be Amount {value: 1}\n  return 0\n",
        "E_TYPE",
    );
}

#[test]
fn missing_source_table_never_grants_new_owner_access() {
    let source = SourceStore::default().add("missing.rava", b"closed type Account has\n  value of Int\ndef main() ret Int =\n  return Account {value: 1}.value\n", SourceLimit::default()).unwrap();
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    assert_eq!(checker.check_all().unwrap_err().code, "E_TYPE");
}

#[test]
fn nested_extraction_and_queries_preserve_each_source_access_boundary() {
    let model = "domain Model\npublic closed type Secret has\n  value of Int\npublic type Envelope has\n  secret of Secret\npublic def make() ret Envelope =\n  return Envelope {secret: Secret {value: 42}}\n";
    for (result, body) in [
        (
            "Option of Int",
            "return extract path \"secret.value\" from value",
        ),
        (
            "List of Int",
            "return from [value] as envelope\n    then transform each to envelope.secret.value as amount",
        ),
        (
            "List of M.Envelope",
            "return from [value] as envelope\n    keep those where envelope.secret.value > 0",
        ),
    ] {
        let app = format!(
            "domain App\nimport Model as M\ndef main() ret {result} =\n  let value be call M.make()\n  {body}\n"
        );
        let error = Fixture::new(model, &app).check().unwrap_err();
        assert_eq!(error.code, "E_PRIVATE", "{app}: {error:?}");
        assert!(!format!("{error:?}").contains("field `value`"));
    }
}

#[test]
fn component_properties_use_the_same_construction_boundary() {
    for declaration in [
        "public closed type Properties has\n  title of String",
        "public type Properties has\n  title of String\n  and private secret of Int",
    ] {
        let model = format!(
            "domain Model\n{declaration}\npublic def panel(properties of Properties, children of List of Ui) ret Ui =\n  return jsx\"\"\"<p>Hello</p>\"\"\"\n"
        );
        let app = "domain App\nimport Model as M\ndef main() ret Ui =\n  return jsx\"\"\"<M.Panel title=\"Hello\" />\"\"\"\n";
        assert_eq!(
            Fixture::new(&model, app).check().unwrap_err().code,
            "E_PRIVATE"
        );
    }
}

#[test]
fn public_closed_variant_hides_cases_and_accepts_whole_value_fallback() {
    let model = "domain Model\npublic closed type Choice is either\n  SecretCase with Int\n  or OtherSecret\npublic def make() ret Choice =\n  return Choice.SecretCase with 42\n";
    let prefix =
        "domain App\nimport Model as M\ndef main() ret Int =\n  let value be call M.make()\n";
    assert!(
        Fixture::new(
            model,
            &format!("{prefix}  return when value\n    is anything where false then\n      yield 1\n    otherwise\n      yield 0\n")
        )
        .check()
        .is_ok()
    );
    let error = Fixture::new(model, &format!("{prefix}  return when value\n    is M.Choice.SecretCase with n then\n      yield n\n    otherwise\n      yield 0\n")).check().unwrap_err();
    assert_eq!(error.code, "E_PRIVATE");
    assert!(!format!("{error:?}").contains("OtherSecret"));
}

#[test]
fn comparison_associations_require_both_target_and_key_source_ownership() {
    let model = "domain Model\npublic closed type Day has\n  ordinal of Int\npublic def key(from value of Day) ret Int =\n  return value.ordinal\n";
    let app = "domain App\nimport Model as M\nalias Date to M.Day\nDate supports order using function key\ndef key(from value of M.Day) ret Int =\n  return 0\ndef main() ret Int =\n  return 0\n";
    let error = Fixture::new(model, app).check().unwrap_err();
    assert_eq!(error.code, "E_TYPE");
    assert!(error.message.contains("declaring module"));
    let app = "domain App\nimport Model as M\nclosed type Day has\n  ordinal of Int\n  supports order using function key\ndef key(from value of Day) ret Int =\n  return value.ordinal\ndef main() ret Int =\n  return 0\n";
    let fixture = Fixture::new(model, app);
    let package = Package::load(&fixture.0.join("rava.toml")).unwrap();
    let (mut module, calls) = package.linked_with_standard(true, None).unwrap();
    // Qualified keys are rejected by source syntax. Exercise the independent
    // checker boundary with an internally linked foreign ordinary function.
    module.comparisons[0].key = "Model.key".into();
    let mut checker = Checker::with_standard(&module, false, None, &calls).unwrap();
    let error = checker.check_all().unwrap_err();
    assert_eq!(error.code, "E_TYPE");
    assert!(error.message.contains("type's module"), "{error:?}");
}

#[test]
fn generic_function_values_keep_inferred_storage_prerequisites() {
    let source = "closed type Box with any T has\n  value of T\n  supports equality using function key\ndef key with any T(from box of Box of (T)) ret Int =\n  return 0\ndef same with any T(left of Box of (T), right of Box of (T)) ret Bool =\n  return left is right\ndef one() ret Int =\n  return 1\ndef main() ret Bool =\n  let compare as Function (left of Box of (Function () ret (Int) requires []), right of Box of (Function () ret (Int) requires [])) ret (Bool) requires [] be function same\n  let box be Box {value: function one}\n  return call compare(left: box, right: box)\n";
    let error = fails(source, "E_TYPE");
    assert!(
        error
            .message
            .contains("contains mutable, affine or function storage"),
        "{error:?}"
    );
}

#[test]
fn safety_fixed_point_handles_expanding_storage_without_forcing_comparison() {
    let source = "type Expanding with any T is either\n  End\n  or More with Expanding of (List of T)\ndef main() ret Int =\n  return 0\n";
    passes(source);
    let compared = source.replace("def main()", "def same(left of Expanding of (Int), right of Expanding of (Int)) ret Bool =\n  return left is right\ndef main()");
    fails(&compared, "E_LIMIT");
    let hidden_function = "type R with any T is either\n  Value with T\n  or More with R of (Function () ret (Int) requires [])\nclosed type Box has\n  value of R of (Int)\n  supports equality using function key\ndef key(from value of Box) ret Int =\n  return 0\n";
    fails(hidden_function, "E_TYPE");
}

#[test]
fn owner_construction_accepts_matching_validation_evidence() {
    passes(
        "rule positive for Int =\n  it > 0\nclosed type Amount has\n  value of Validated of Int by positive\ndef main() ret Int =\n  return when 42 must satisfy positive\n    is perfect with checked then\n      let amount be Amount {value: checked}\n      yield amount.value.value\n    is imperfect with issue then\n      yield 0\n",
    );
}

#[test]
fn owner_access_requires_the_exact_checked_snapshot_revision() {
    let text = "closed type Day has\n  ordinal of Int\ndef main() ret Int =\n  return 0\n";
    let mut store = SourceStore::default();
    let source = store
        .add("same.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let revision = store
        .revise(source.file(), text.as_bytes(), SourceLimit::default())
        .unwrap();
    let other = store
        .add("same.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let package = Package::standalone_with_context(
        source.clone(),
        &crate::standard::StandardContext::capture(),
    )
    .unwrap();
    check_package(&package, |checker| {
        let ty = Ty::Named("Day".into(), vec![]);
        assert!(
            checker
                .source_construction(&ty, source.span(0..0).unwrap())
                .is_ok()
        );
        for unowned in [&revision, &other] {
            assert_eq!(
                checker
                    .source_construction(&ty, unowned.span(0..0).unwrap())
                    .unwrap_err()
                    .code,
                "E_PRIVATE"
            );
        }
    })
    .unwrap();
}

#[test]
fn operators_generic_bounds_collections_and_queries_share_comparison_admission() {
    let prefix = "closed type Day has\n  ordinal of Int\n  supports order using function key\ndef key(from value of Day) ret Int =\n  return value.ordinal\ndef same with any T(left of T, right of T) ret Bool where T supports equality =\n  return left is right\n";
    for body in [
        "let result be day is day",
        "let result be day < day",
        "let result be call same(left: day, right: day)",
        "let result be call unique values(in: [day])",
        "let result be call ordered values(in: call unique values(in: [day]))",
        "let result be when call checked dictionary(in: [(day, 1)])\n    is perfect with dictionary then\n      yield 1\n    is imperfect with issue then\n      yield 0",
        "let result be from [day] as row\n    then sort by row ascending",
        "let result be from [day] as row\n    then group by row as grouped",
    ] {
        let source = format!(
            "{prefix}def main() ret Int =\n  let day be Day {{ordinal: 1}}\n  {body}\n  return 0\n"
        );
        passes(&source);
        fails(
            &source.replace("  supports order using function key\n", ""),
            "E_TYPE",
        );
    }
    let equality_only = prefix.replace("supports order", "supports equality");
    passes(&format!(
        "{equality_only}def main() ret Bool =\n  let day be Day {{ordinal: 1}}\n  return day is day\n"
    ));
    fails(
        &format!(
            "{equality_only}def main() ret Bool =\n  let day be Day {{ordinal: 1}}\n  return day < day\n"
        ),
        "E_TYPE",
    );
}

#[test]
fn spelling_result_proofs_leave_inference_state_unchanged_on_all_outcomes() {
    checked(
        "closed type Box with any T has\n  value of T\n  supports equality using function box key\ndef box key with any T(from box of Box of (T)) ret Int =\n  return 0\ndef main() ret Int =\n  return 42\n",
        |checker| {
            let mut original = checker.clone();
            original.assistance_enabled = true;
            original.comparison_safety.borrow_mut().clear();
            original.comparison_safety.borrow_mut().insert(usize::MAX);
            let concept = original.concepts["Box"].clone();
            let ty = Ty::Named("Box".into(), vec![original.rigid(concept.parameters[0])]);
            let at = concept.declaration_span;
            let state = |checker: &Checker<'_>| (
                checker.comparison_safety.borrow().clone(),
                format!("{:?}", checker.semantic_origins.borrow()),
                format!("{:?}", checker.narrative_type_requests.borrow()),
                format!("{:?}", checker.requirements),
                checker.rigid_requirements.clone(),
                checker.solver.work(),
            );
            let before = state(&original);
            assert!(original.comparison_candidate_support(&ty, Requirement::Equality, at));
            assert_eq!(state(&original), before);
            assert!(!original.comparison_candidate_support(&Ty::Bool, Requirement::Order, at));
            assert_eq!(state(&original), before);
            // This proof reaches selected-cycle rejection after collecting safety.
            let CheckedComparison::Selected(selection) = &mut original.concepts.get_mut("Box").unwrap().comparison else { panic!("selected") };
            selection.result = ty.clone();
            assert!(!original.comparison_candidate_support(&ty, Requirement::Equality, at));
            assert_eq!(state(&original), before);
            // Permit copying and only one graph step, forcing the bounded error path.
            let copied = original.solver.clone_work(50_000).saturating_add(
                original.module.tokens.len().saturating_mul(original.functions.len() + 1),
            );
            assert!(copied < 49_999);
            original.assistance_work.set(50_000 - copied - 1);
            assert!(!original.comparison_candidate_support(&ty, Requirement::Equality, at));
            assert_eq!(original.assistance_work.get(), 50_000);
            assert_eq!(state(&original), before);
            original.assistance_enabled = false;
            original.assistance_work.set(0);
            assert!(!original.comparison_candidate_support(&ty, Requirement::Equality, at));
            assert_eq!(original.assistance_work.get(), 0);
            assert_eq!(state(&original), before);
        },
    ).unwrap();
}
