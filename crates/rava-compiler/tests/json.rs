mod support;
use rava_source::{SourceLimit, SourceStore};
fn source(text: &str) -> std::sync::Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add("json.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn run(text: &str) -> String {
    let s = source(text);
    let p = rava_compiler::compile(&s).unwrap_or_else(|e| panic!("{text}\n{e:?}"));
    rava_reference::execute(&p, Default::default())
        .unwrap_or_else(|e| panic!("{text}\n{e:?}"))
        .output
}
#[test]
fn exact_literals_and_render_order() {
    assert_eq!(
        run(r#"def main() ret String =
  return call render canonical json(value: json"""{"z": -123.00, "a": [1.230e-2, 1e20, null, true]}""")
"#),
        "{\"a\":[0.0123,100000000000000000000,null,true],\"z\":-123}\n"
    );
    assert_eq!(
        run(r#"def main() ret String =
  return call render json(value: json"""{"z": 1, "a": 2}""")
"#),
        "{\"z\":1,\"a\":2}\n"
    );
}
#[test]
fn holes_and_closed_reason_family() {
    assert_eq!(
        run(r#"def main() ret String =
  let s be "$${unbound} $$$$ \"\n"
  let i be -42
  let b be true
  let j be json"""[null]"""
  let f be call finite decimal(value: 1.25)
  return when f
    is perfect with decimal then
      yield call render json(value: json"""[${s}, ${i}, ${b}, ${j}, ${decimal}, "$${literal}"]""")
    is imperfect with reason then
      yield "failed"
"#),
        "[\"${unbound} $$ \\\"\\n\",-42,true,[null],1.25,\"${literal}\"]\n"
    );
    for (s, reason) in [
        ("{", "MalformedSyntax"),
        ("{\\\"a\\\":1,\\\"a\\\":2}", "DuplicateKey"),
    ] {
        let text = format!(
            "def main() ret Outcome of Json because JsonIssue =\n  return call parse json(from: \"{s}\")\n"
        );
        assert_eq!(run(&text), format!("imperfect(JsonIssue.{reason})\n"));
    }
    assert_eq!(
        run(
            "def main() ret Outcome of FiniteDecimal because JsonIssue =\n  let n be 1 / 3\n  return when n\n    is perfect with n then\n      yield call finite decimal(value: n)\n    is imperfect with why then\n      yield imperfect with JsonIssue.UnsupportedValue\n"
        ),
        "imperfect(JsonIssue.NonTerminatingNumber)\n"
    );
}
#[test]
fn equality_is_structural_and_objects_ignore_order() {
    assert_eq!(
        run(r#"def main() ret Bool =
  let a be json"""{"z":[1,2],"a":1.00}"""
  let b be json"""{"a":1e0,"z":[1.0,2]}"""
  return a == b and a != json"""{"a":1,"z":[2,1]}"""
"#),
        "true\n"
    );
}
#[test]
fn diagnostics_retain_original_bytes() {
    for (body, code, fragment) in [
        (r#"[${missing}]"#, "E_SCOPE", "missing"),
        (r#"[${x}]"#, "E_TYPE", "x"),
        (r#"{"é":1,"\u00e9":2}"#, "E_FORMAT", r#""\u00e9""#),
    ] {
        let text = format!(
            "def main() ret Json =\r\n  let note be \"🌱\"\r\n  let x be 1.0\r\n  return json\"\"\"{body}\"\"\"\r\n"
        );
        let s = source(&text);
        let errors = rava_compiler::compile(&s).unwrap_err();
        assert_eq!(errors[0].code, code, "{errors:?}");
        assert_eq!(s.slice(errors[0].labels[0].span).unwrap(), fragment);
    }
}
#[test]
fn opaque_and_non_ordered() {
    for body in [
        "return Json {root: DataNode.NullNode}",
        "let j be json\"\"\"null\"\"\"\n  return j's root",
        "return json\"\"\"1\"\"\" < json\"\"\"2\"\"\"",
    ] {
        let errors = rava_compiler::compile(&source(&format!("def main() ret Bool =\n  {body}\n")))
            .unwrap_err();
        assert_eq!(errors[0].code, "E_TYPE", "{errors:?}");
    }
}
#[test]
fn constants_and_closure_holes_remain_dependencies() {
    assert_eq!(
        run(r#"let label be "global"
let doc be json"""{"value":${label}}"""
def main() ret String =
  let label be "local"
  let f be function () ret Json =
    return json"""[${label},${doc}]"""
  return call render json(value: call f())
"#),
        "[\"local\",{\"value\":\"global\"}]\n"
    );
}
#[test]
fn core_rejects_forged_json_layout_and_operations() {
    let s = source("def main() ret Json =\n  return json\"\"\"null\"\"\"\n");
    let p = rava_compiler::compile(&s).unwrap();
    let json = p
        .metadata()
        .iter()
        .find(|m| m.role == rava_core::TypeRole::Json)
        .unwrap()
        .ty;
    let rava_core::Type::Record(id) = json else {
        panic!()
    };
    let verify = |functions, records, metadata| {
        support::reverify(&p, functions, records, p.variants().to_vec(), metadata)
    };
    let mut records = p.records().to_vec();
    records[id.0].fields[0].ty = rava_core::Type::String;
    assert!(verify(p.functions().to_vec(), records, p.metadata().to_vec()).is_err());
    let mut metadata = p.metadata().to_vec();
    metadata.iter_mut().find(|m| m.ty == json).unwrap().role = rava_core::TypeRole::Nominal;
    assert!(verify(p.functions().to_vec(), p.records().to_vec(), metadata).is_err());
    let mut functions = p.functions().to_vec();
    for f in &mut functions {
        for b in &mut f.blocks {
            for i in &mut b.instructions {
                if let rava_core::Operation::Collection {
                    operation,
                    arguments,
                } = &i.operation
                    && *operation == rava_core::CollectionOp::JsonFromNode
                {
                    i.operation = rava_core::Operation::ConstructRecord {
                        record: id,
                        fields: arguments.clone(),
                    };
                }
            }
        }
    }
    assert!(verify(functions, p.records().to_vec(), p.metadata().to_vec()).is_err());
}
