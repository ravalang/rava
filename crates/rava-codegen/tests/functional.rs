use rava_source::{SourceLimit, SourceStore};
fn emit(source: &str) -> String {
    let snapshot = SourceStore::default()
        .add(
            "native-functional.rava",
            source.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let core = rava_compiler::compile(&snapshot).unwrap();
    rava_codegen::emit(&core).unwrap()
}
#[test]
fn functional_roles_are_registered_before_execution() {
    let ir = emit("def main() ret List of (Option of Int) =\n  return [present with 42, absent]\n");
    let registration = ir.rfind("call void @rava_type_role").unwrap();
    let seal = ir.find("call void @rava_record_schemas_seal()").unwrap();
    assert!(registration < seal);
    assert!(ir[registration..seal].contains("rava_type_label"));
    assert!(ir[registration..seal].contains("rava_type_form"));
    assert!(ir.contains("@rava_type_form_"));
}
#[test]
fn division_reaches_its_checked_native_primitive() {
    let ir = emit("def main() ret Outcome of Number because ArithmeticIssue =\n  return 1/3\n");
    assert!(ir.contains("call i64 @rava_exact_divide("));
    assert!(ir.contains("rava_variant_new"));
}
#[test]
fn invalid_function_dispatch_ends_in_a_nonreturning_runtime_call() {
    let ir = emit(
        "def answer(value of Int) ret Int =\n  return value\ndef main() ret Int =\n  let callback be function answer\n  return call callback(value: 42)\n",
    );
    assert!(ir.contains("declare void @rava_invalid_function() noreturn"));
    assert!(ir.contains("call void @rava_invalid_function()\n  unreachable"));
}
