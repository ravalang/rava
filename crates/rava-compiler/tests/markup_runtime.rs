mod support;
use rava_core::{Type, VerifiedProgram};
use rava_runtime::{NO_PAYLOAD, Runtime, RuntimeError};
fn program() -> VerifiedProgram {
    let source = rava_source::SourceStore::default()
        .add(
            "runtime.rava",
            br#"def main() ret Outcome of String because FormatIssue =
  let html be html"""<p>x</p>"""
  let ui be call ui from html(value: html)
  let md be markdown"""hello"""
  let url be call safe url(from: "https://example.com")?
  return perfect with call render ui(value: ui)
"#,
            Default::default(),
        )
        .unwrap();
    rava_compiler::compile(&source).unwrap()
}
fn kind(p: &VerifiedProgram, name: &str) -> u32 {
    p.metadata()
        .iter()
        .find(|m| m.display_name == name)
        .unwrap_or_else(|| panic!("missing {name}"))
        .ty
        .native_kind()
}
fn schemas(p: &VerifiedProgram, r: &mut Runtime) -> Result<(), RuntimeError> {
    for (id, record) in p.records().iter().enumerate() {
        let k = Type::Record(rava_core::RecordId(id)).native_kind();
        r.schema_begin(k, record.fields.len())?;
        for c in record.name.chars() {
            r.schema_name(k, None, c as u32)?;
        }
        for (i, f) in record.fields.iter().enumerate() {
            r.schema_field(k, i, f.ty.native_kind())?;
            for c in f.name.chars() {
                r.schema_name(k, Some(i), c as u32)?;
            }
        }
    }
    for (id, v) in p.variants().iter().enumerate() {
        let k = Type::Variant(rava_core::VariantId(id)).native_kind();
        r.variant_schema_begin(k, v.cases.len())?;
        for c in v.name.chars() {
            r.variant_schema_name(k, None, c as u32)?;
        }
        for (i, c) in v.cases.iter().enumerate() {
            r.variant_schema_case(k, i, c.payload.map_or(NO_PAYLOAD, Type::native_kind))?;
            for ch in c.name.chars() {
                r.variant_schema_name(k, Some(i), ch as u32)?;
            }
        }
    }
    for m in p.metadata() {
        let k = m.ty.native_kind();
        r.type_role(k, m.role as u32)?;
        for c in m.display_name.chars() {
            r.type_label(k, c as u32)?;
        }
    }
    r.seal_schemas()
}
fn runtime(p: &VerifiedProgram, heap: usize) -> Runtime {
    let mut r = Runtime::with_heap_budget(Default::default(), heap);
    schemas(p, &mut r).unwrap();
    r.enter().unwrap();
    r
}
#[test]
fn opaque_roots_and_wrong_nominal_handles_are_rejected() {
    let p = program();
    let mut r = runtime(&p, 16 << 20);
    for name in ["Html", "Ui", "Markdown", "SafeUrl", "MarkupAttribute"] {
        assert!(r.start_record(kind(&p, name)).is_err(), "{name}");
    }
    let string = r.allocate_string("<p>x</p>".into()).unwrap();
    assert!(r.collection(78, &[(string, kind(&p, "Html"))], 4).is_err());
    let ui = r.collection(83, &[(string, 4)], kind(&p, "Ui")).unwrap();
    assert!(r.collection(78, &[(ui, kind(&p, "Html"))], 4).is_err());
    assert!(r.collection(87, &[(ui, kind(&p, "Ui"))], 4).is_ok());
}
#[test]
fn duplicate_nominal_identity_is_rejected_by_core_and_abi() {
    let p = program();
    let mut metadata = p.metadata().to_vec();
    let html = kind(&p, "Html");
    metadata
        .iter_mut()
        .find(|m| m.ty.native_kind() == html)
        .unwrap()
        .display_name = "Ui".into();
    assert!(
        support::reverify(
            &p,
            p.functions().to_vec(),
            p.records().to_vec(),
            p.variants().to_vec(),
            metadata
        )
        .is_err()
    );
    let mut r = Runtime::default();
    schemas(&p, &mut r).unwrap();
    assert!(r.type_label(html, 'x' as u32).is_err());
}
#[test]
fn output_limit_rolls_back_and_preserves_shared_input() {
    let p = program();
    let mut r = runtime(&p, 64 << 20);
    let text = r.allocate_string("&".repeat(220_000)).unwrap();
    let ui = r.collection(83, &[(text, 4)], kind(&p, "Ui")).unwrap();
    let before = (r.live_values(), r.charged_bytes());
    assert!(matches!(
        r.collection(87, &[(ui, kind(&p, "Ui"))], 4),
        Err(RuntimeError::Limit(_))
    ));
    assert_eq!((r.live_values(), r.charged_bytes()), before);
    let html = r
        .collection(86, &[(ui, kind(&p, "Ui"))], kind(&p, "Html"))
        .unwrap();
    assert!(r.record_kind(html).is_ok());
    assert_eq!(r.get_string(text).unwrap().len(), 220_000);
}
#[test]
fn small_heap_supports_small_documents_and_limits_large_scratch() {
    let p = program();
    let mut r = runtime(&p, 96 << 10);
    let text = r.allocate_string("hello".into()).unwrap();
    let ui = r.collection(83, &[(text, 4)], kind(&p, "Ui")).unwrap();
    let rendered = r.collection(87, &[(ui, kind(&p, "Ui"))], 4).unwrap();
    assert_eq!(r.get_string(rendered).unwrap(), "hello");
    let large = r.allocate_string("x".repeat(10_000)).unwrap();
    let before = (r.live_values(), r.charged_bytes());
    assert!(matches!(
        r.collection(83, &[(large, 4)], kind(&p, "Ui")),
        Err(RuntimeError::Limit(_))
    ));
    assert_eq!((r.live_values(), r.charged_bytes()), before);
    assert_eq!(r.get_string(text).unwrap(), "hello");
}
fn list(r: &mut Runtime, p: &VerifiedProgram, kind: u32, values: &[u64]) -> u64 {
    let pair = p.variants()[(kind - rava_runtime::VARIANT_KIND_BASE) as usize].cases[1]
        .payload
        .unwrap()
        .native_kind();
    let fields = &p.records()[(pair - rava_runtime::RECORD_KIND_BASE) as usize].fields;
    let mut tail = r.new_variant(kind, 0, 0, NO_PAYLOAD).unwrap();
    for value in values.iter().rev() {
        let record = r.start_record(pair).unwrap();
        r.record_set(record, 0, *value, fields[0].ty.native_kind())
            .unwrap();
        r.record_set(record, 1, tail, kind).unwrap();
        r.seal_record(record).unwrap();
        tail = r.new_variant(kind, 1, record, pair).unwrap();
    }
    tail
}
fn data(r: &mut Runtime, p: &VerifiedProgram, v: &rava_format::Value) -> u64 {
    let node = kind(p, "DataNode");
    match v {
        rava_format::Value::String(s) => {
            let value = r.allocate_string(s.clone()).unwrap();
            r.new_variant(node, 3, value, 4).unwrap()
        }
        rava_format::Value::Array(a) => {
            let list_kind = p.variants()[(node - rava_runtime::VARIANT_KIND_BASE) as usize].cases
                [4]
            .payload
            .unwrap()
            .native_kind();
            let items: Vec<_> = a.iter().map(|v| data(r, p, v)).collect();
            let payload = list(r, p, list_kind, &items);
            r.new_variant(node, 4, payload, list_kind).unwrap()
        }
        _ => panic!("test carrier"),
    }
}
#[test]
fn malformed_private_markdown_carriers_fail_atomically() {
    use rava_format::markup::{a, s};
    let p = program();
    let mut r = runtime(&p, 8 << 20);
    let node = kind(&p, "DataNode");
    let list_kind = p.variants()[(node - rava_runtime::VARIANT_KIND_BASE) as usize].cases[4]
        .payload
        .unwrap()
        .native_kind();
    for events in [
        vec![a(vec![s("item")]), a(vec![s("end"), s("item")])],
        vec![
            a(vec![s("paragraph")]),
            a(vec![s("paragraph")]),
            a(vec![s("end"), s("paragraph")]),
            a(vec![s("end"), s("paragraph")]),
        ],
        vec![a(vec![s("heading"), s("7")])],
        vec![a(vec![s("text"), s("outside block")])],
        vec![a(vec![s("unknown")])],
    ] {
        let values: Vec<_> = events.iter().map(|v| data(&mut r, &p, v)).collect();
        let values = list(&mut r, &p, list_kind, &values);
        let before = (r.live_values(), r.charged_bytes());
        assert!(
            r.collection(93, &[(values, list_kind)], kind(&p, "Markdown"))
                .is_err()
        );
        assert_eq!((r.live_values(), r.charged_bytes()), before);
    }
}
#[test]
fn core_rejects_wrong_document_root_type() {
    let p = program();
    let mut records = p.records().to_vec();
    let html = kind(&p, "Html");
    records[(html - rava_runtime::RECORD_KIND_BASE) as usize].fields[0].ty = Type::String;
    assert!(
        support::reverify(
            &p,
            p.functions().to_vec(),
            records,
            p.variants().to_vec(),
            p.metadata().to_vec()
        )
        .is_err()
    );
}
#[test]
fn application_grant_maximum_and_revocation_cover_all_operations() {
    for expression in [
        r#"call safe application url(from: "/reports/longer-than-budget", using: routes)"#,
        r#"call parse application html(from: "<a href='/reports/longer-than-budget'>x</a>", using: routes)"#,
        r#"call markdown to application html(value: markdown"""[x](/reports/longer-than-budget)""", using: routes)"#,
        r#"call safe application url(from: "https://a/long/../b", using: routes)"#,
        r#"call parse application html(from: "<a href='https://a/long/../b'>x</a>", using: routes)"#,
        r#"call markdown to application html(value: markdown"""[x](https://a/long/../b)""", using: routes)"#,
    ] {
        let source = format!(
            "def main(routes of ApplicationUrls) ret Bool =\n  return when {expression}\n    is perfect with value then\n      yield false\n    is imperfect with why then\n      yield why is FormatIssue.UnsafeUrl\n"
        );
        let snapshot = rava_source::SourceStore::default()
            .add("grant.rava", source.as_bytes(), Default::default())
            .unwrap();
        let p = rava_compiler::compile(&snapshot).unwrap();
        let request = rava_host::Request {
            file_policy: None,
            provider: None,
            name: "routes".into(),
            kind: rava_host::Kind::ApplicationUrls,
            root: Some("/reports/".into()),
            maximum: 16,
            persistence: rava_host::Persistence::Written,
        };
        let mut host = rava_host::Host::memory();
        let grant = host.grant(request.clone()).unwrap();
        assert_eq!(
            rava_reference::execute_with_host(&p, Default::default(), host, vec![grant])
                .unwrap()
                .output,
            "true\n"
        );
        let mut host = rava_host::Host::memory();
        let grant = host.grant(request).unwrap();
        host.revoke(grant).unwrap();
        assert!(
            rava_reference::execute_with_host(&p, Default::default(), host, vec![grant]).is_err()
        );
    }
}
