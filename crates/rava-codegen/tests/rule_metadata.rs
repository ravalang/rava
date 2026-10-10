use rava_source::{SourceLimit, SourceStore};

#[test]
fn native_and_test_entry_register_exact_rule_bytes_before_sealing() {
    for public in [false, true] {
        let text = format!(
            "domain Rules\n{}rule positive for Int =\n  it > 0\ndef main() ret Assessment of (Int) =\n  return -1 should satisfy positive\n",
            if public { "public " } else { "" }
        );
        let source = SourceStore::default()
            .add("rules.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let program = rava_compiler::compile(&source).unwrap();
        assert_eq!(program.rules().len(), 1);
        let expected = serde_json::to_vec(&program.rules()[0]).unwrap();
        for ir in [
            rava_codegen::emit(&program).unwrap(),
            rava_codegen::emit_test(&program, &"a".repeat(64)).unwrap(),
        ] {
            let line = ir
                .lines()
                .find(|line| line.starts_with("@rava_rule_0 ="))
                .unwrap();
            let escaped = line.split("c\"").nth(1).unwrap().strip_suffix('"').unwrap();
            let bytes: Vec<u8> = escaped
                .as_bytes()
                .chunks_exact(3)
                .map(|chunk| {
                    assert_eq!(chunk[0], b'\\');
                    u8::from_str_radix(std::str::from_utf8(&chunk[1..]).unwrap(), 16).unwrap()
                })
                .collect();
            assert_eq!(escaped.len() % 3, 0);
            assert_eq!(bytes, expected);
            let call = format!(
                "call void @rava_type_rule(ptr @rava_rule_0, i64 {})",
                expected.len()
            );
            assert_eq!(ir.matches(&call).count(), 1);
            assert!(
                ir.find(&call).unwrap() < ir.find("call void @rava_record_schemas_seal()").unwrap()
            );
        }
    }
}

#[test]
fn programs_without_rule_use_have_no_rule_registration() {
    let source = SourceStore::default()
        .add(
            "ordinary.rava",
            b"def main() ret Bool =\n  return true\n",
            SourceLimit::default(),
        )
        .unwrap();
    let program = rava_compiler::compile(&source).unwrap();
    assert!(program.rules().is_empty());
    let ir = rava_codegen::emit(&program).unwrap();
    assert!(!ir.contains("@rava_rule_0"));
    assert!(!ir.contains("call void @rava_type_rule("));
}
