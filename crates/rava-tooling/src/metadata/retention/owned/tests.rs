use super::*;
use rava_source::{
    SourceLimit, SourceStore,
    identity::{ModuleIdentity, SymbolKey, SymbolKind},
};

fn text(value: &str) -> String {
    let mut copied = String::with_capacity(value.len() + 47);
    copied.push_str(value);
    copied
}
fn independent(value: &Value) -> usize {
    match value {
        Value::String(text) => text.capacity(),
        Value::Array(values) => {
            values.capacity() * size_of::<Value>() + values.iter().map(independent).sum::<usize>()
        }
        Value::Object(values) => {
            // Pinned LeafNode owns a parent pointer, two u16 controls and
            // eleven K/V slots. InternalNode adds twelve child pointers; four
            // pointer-sized controls conservatively include alignment/header.
            let node =
                (12 + 4) * size_of::<usize>() + 11 * (size_of::<String>() + size_of::<Value>());
            let nodes = 1 + values.len().saturating_sub(1) / 5;
            nodes * node
                + values
                    .iter()
                    .map(|(key, value)| key.capacity() + independent(value))
                    .sum::<usize>()
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => 0,
    }
}
fn object(count: usize) -> Value {
    let mut value = serde_json::Map::new();
    for index in 0..count {
        let mut items = Vec::with_capacity(13);
        items.extend([
            Value::Null,
            Value::Bool(true),
            Value::from(42),
            Value::from(0.125),
            Value::String(text("café 😀\r\n")),
        ]);
        value.insert(text(&format!("field {index}")), Value::Array(items));
    }
    Value::Object(value)
}

#[test]
fn finished_json_capacity_receipt_covers_all_values_and_btree_occupancy_boundaries() {
    for count in [0, 1, 5, 6, 10, 11, 12, 70, 71, 72] {
        let value = object(count);
        let expected = independent(&value);
        assert_eq!(
            json_heap_storage(&value, expected),
            Ok(expected),
            "count={count}"
        );
        assert!(json_heap_storage(&value, expected - 1).is_err());
        assert!(
            rava_compiler::metadata::projected_json_storage(&value, usize::MAX).unwrap() > expected
        );
    }
    let mut removed = object(1);
    removed.as_object_mut().unwrap().remove("field 0");
    assert_eq!(
        json_heap_storage(&removed, usize::MAX),
        json_heap_storage(&object(0), usize::MAX)
    );
    assert!(
        json_heap_storage(&removed, usize::MAX).unwrap() > 0,
        "possible retained empty root"
    );
    for value in [Value::Null, Value::Bool(false), Value::from(71)] {
        assert_eq!(
            json_heap_storage(&value, 0),
            Ok(0),
            "root header belongs to its containing owner"
        );
    }
}

#[test]
fn tooling_typed_copy_retains_actual_key_heap_and_restores_short_staging() {
    let mut names = Vec::with_capacity(7);
    names.extend([text("unicode 😀"), text("field")]);
    let original = SymbolKey {
        module: ModuleIdentity::Local {
            instance: text(&"a".repeat(64)),
            domain: text("App"),
        },
        kind: SymbolKind::Field,
        name: names,
    };
    let source = SourceStore::default()
        .add(
            "/typed-tooling.rava",
            b"# retained\n",
            SourceLimit::default(),
        )
        .unwrap();
    let at = source.span(2..10).unwrap();
    let heap = |key: &SymbolKey| {
        let ModuleIdentity::Local { instance, domain } = &key.module else {
            panic!()
        };
        instance.capacity()
            + domain.capacity()
            + key.name.capacity() * size_of::<String>()
            + key.name.iter().map(String::capacity).sum::<usize>()
    };
    let baseline = 3007 + size_of::<SymbolKey>() + heap(&original);
    let mut first = Memory::new(baseline, at).unwrap();
    let copied = first.copy(&original).unwrap();
    let retained = heap(&copied);
    assert_eq!(first.used(), baseline + retained);
    assert_eq!(copied, original);
    let mut exact = Memory::new(baseline, at).unwrap();
    exact.maximum = first.peak();
    assert_eq!(exact.copy(&original).unwrap(), original);
    let pointer = original.name.as_ptr();
    let mut short = Memory::new(baseline, at).unwrap();
    short.maximum = first.peak() - 1;
    let failure = short.copy(&original).unwrap_err();
    assert_eq!(short.used(), baseline);
    assert_eq!(failure.code, "E_LIMIT");
    assert_eq!(failure.labels[0].span, at);
    assert_eq!(original.name.as_ptr(), pointer);
}

#[test]
fn finished_measurement_keeps_projection_receipt_and_workspace_until_reconciliation() {
    let input = object(12);
    let source = SourceStore::default()
        .add(
            "/finished-tooling.rava",
            b"# retained\n",
            SourceLimit::default(),
        )
        .unwrap();
    let at = source.span(2..10).unwrap();
    let caller = 701 + size_of::<Value>() + independent(&input);
    let stage = |maximum| {
        let mut memory = Memory::new(caller, at).unwrap();
        memory.maximum = maximum;
        let output = memory.value(&input)?;
        let projected = memory.used();
        let heap = memory.finished_storage(|| json_heap_storage(&output, usize::MAX))?;
        assert_eq!(memory.used(), projected);
        assert!(memory.peak() >= projected + workspace_bytes());
        assert_eq!(heap, independent(&output));
        memory.replace_since(caller, size_of::<Value>() + heap)?;
        Ok::<_, rava_source::Diagnostic>((memory, output))
    };
    let (ordinary, expected) = stage(32 * 1024 * 1024).unwrap();
    let (exact, copied) = stage(ordinary.peak()).unwrap();
    assert_eq!(copied, expected);
    assert_eq!(
        exact.used(),
        caller + size_of::<Value>() + independent(&copied)
    );
    assert!(stage(ordinary.peak() - 1).is_err());
    assert_eq!(input, object(12));
}

#[test]
fn finished_json_keeps_existing_depth_and_canonical_encoding_guards() {
    let mut deep = Value::Null;
    for _ in 0..129 {
        deep = Value::Array(vec![deep]);
    }
    assert!(json_heap_storage(&deep, usize::MAX).is_err());
    let wide = Value::String("é".repeat(crate::metadata::MAX_EXPORT_BYTES / 6 + 1));
    assert!(json_heap_storage(&wide, usize::MAX).is_err());
}
