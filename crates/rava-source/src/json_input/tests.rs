use super::*;

struct Budget {
    used: usize,
    maximum: usize,
}
impl Budget {
    fn new(maximum: usize) -> Self {
        Self { used: 0, maximum }
    }
}
impl DocumentBudget for Budget {
    fn remaining(&self) -> usize {
        self.maximum - self.used
    }
    fn reserve(&mut self, bytes: usize) -> Result<(), InputError> {
        let next = self
            .used
            .checked_add(bytes)
            .ok_or(InputError("test limit"))?;
        if next > self.maximum {
            return Err(InputError("test limit"));
        }
        self.used = next;
        Ok(())
    }
}
#[test]
fn transport_fields_preserve_decoded_unicode_and_borrowed_array_order() {
    let bytes = br#" { "value": [null, 42, "Caf\u00e9 \ud83c\udf31"], "ver\u0073ion": 2 } "#;
    let mut budget = Budget::new(65_536);
    let document = Document::parse(bytes, bytes.len(), &mut budget).unwrap();
    assert_eq!(document.charge(), budget.used);
    let root = document.root();
    root.fields(&["version", "value"]).unwrap();
    assert_eq!(root.field("version").unwrap().number().unwrap(), 2);
    let mut values = root.field("value").unwrap().array(3).unwrap();
    assert_eq!(values.len(), 3);
    assert!(values.next().unwrap().is_null());
    assert_eq!(values.len(), 2);
    assert_eq!(values.next().unwrap().number().unwrap(), 42);
    let text = values.next().unwrap();
    assert!(text.matches("Café 🌱").unwrap());
    assert_eq!(text.text_len().unwrap(), "Café 🌱".len());
    let before = budget.used;
    let output = text.text(64, Some(&mut budget)).unwrap();
    assert_eq!(output, "Café 🌱");
    assert_eq!(budget.used - before, output.capacity());
    assert!(values.is_empty());
    assert_eq!(version(bytes, bytes.len()).unwrap(), 2);
}
#[test]
fn closed_fields_accept_full_mask_and_reject_duplicates_or_unknowns() {
    let names: Vec<String> = (0..64).map(|i| format!("field{i}")).collect();
    let expected: Vec<&str> = names.iter().map(String::as_str).collect();
    let body = names
        .iter()
        .map(|name| format!("\"{name}\":null"))
        .collect::<Vec<_>>()
        .join(",");
    let bytes = format!("{{{body}}}");
    let document =
        Document::parse(bytes.as_bytes(), bytes.len(), &mut Budget::new(65_536)).unwrap();
    document.root().fields(&expected).unwrap();
    assert!(document.root().fields(&expected[..63]).is_err());
    for bytes in [br#"{"a":0,"\u0061":1}"#.as_slice(), br#"{"a":0,"c":1}"#] {
        let document = Document::parse(bytes, bytes.len(), &mut Budget::new(65_536)).unwrap();
        assert!(document.root().fields(&["a", "b"]).is_err());
    }
}
#[test]
fn index_and_decoded_text_charge_exact_live_capacities() {
    let bytes = br#"{"value":"hello"}"#;
    let mut budget = Budget::new(65_536);
    let document = Document::parse(bytes, bytes.len(), &mut budget).unwrap();
    let index = document.charge();
    assert!(Document::parse(bytes, bytes.len(), &mut Budget::new(index)).is_ok());
    assert!(Document::parse(bytes, bytes.len(), &mut Budget::new(index - 1)).is_err());
    assert!(Document::parse(bytes, bytes.len() - 1, &mut Budget::new(index)).is_err());
    let text = document.root().field("value").unwrap();
    assert!(text.text(5, Some(&mut Budget::new(5))).is_ok());
    assert!(text.text(5, Some(&mut Budget::new(4))).is_err());
    assert!(text.text(4, None).is_err());
}
#[test]
fn scanner_rejects_invalid_unsigned_json_unicode_and_depth() {
    for bytes in [
        b"[]".as_slice(),
        br#"{"version":-1}"#,
        br#"{"version":1.0}"#,
        br#"{"version":1e0}"#,
        br#"{"version":01}"#,
        br#"{"version":18446744073709551616}"#,
        br#"{"version":1,"x":"\ud800"}"#,
        br#"{"version":1,"x":"\udc00"}"#,
        br#"{"version":1,"x":"\ud800\u0061"}"#,
        b"{\"version\":1,\"x\":\"\x00\"}",
        b"{\"version\":1,\"x\":\"\xff\"}",
        br#"{"version":1} false"#,
    ] {
        assert!(
            Document::parse(bytes, bytes.len(), &mut Budget::new(65_536)).is_err(),
            "{bytes:?}"
        );
        assert!(version(bytes, bytes.len()).is_err(), "{bytes:?}");
    }
    for (depth, accepted) in [(63, true), (64, false)] {
        let text = format!(
            "{{\"version\":1,\"x\":{}null{}}}",
            "[".repeat(depth),
            "]".repeat(depth)
        );
        assert_eq!(
            Document::parse(text.as_bytes(), text.len(), &mut Budget::new(65_536)).is_ok(),
            accepted
        );
        assert_eq!(version(text.as_bytes(), text.len()).is_ok(), accepted);
    }
    for bytes in [
        br#"{}"#.as_slice(),
        br#"{"version":null}"#,
        br#"{"version":4294967296}"#,
        br#"{"version":1,"ver\u0073ion":2}"#,
    ] {
        assert!(version(bytes, bytes.len()).is_err());
    }
}
