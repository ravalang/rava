use rava_source::{SourceLimit, SourceStore};
fn run(text: &str) -> String {
    let s = SourceStore::default()
        .add("markup.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let p = rava_compiler::compile(&s).unwrap_or_else(|e| panic!("{text}\n{e:?}"));
    rava_reference::execute(&p, Default::default())
        .unwrap_or_else(|e| panic!("{text}\n{e:?}"))
        .output
}
#[test]
fn three_native_bodies() {
    for (source, want) in [
        (
            r####"def main() ret String =
  let name be "<Lina>&"
  return call render html(value: html"""<p>Hello ${name}</p>""")
"####,
            "<p>Hello &lt;Lina&gt;&amp;</p>\n",
        ),
        (
            r####"def main() ret String =
  return call render ui(value: jsx"""<><p>Hello</p><br/></>""")
"####,
            "<p>Hello</p><br>\n",
        ),
        (
            r####"def main() ret Outcome of Html because FormatIssue =
  return call markdown to html(value: markdown"""# Hello

**world**""")
"####,
            "",
        ),
    ] {
        let got = run(source);
        if !want.is_empty() {
            assert_eq!(got, want);
        } else {
            assert!(got.starts_with("perfect("), "{got}");
        }
    }
}

#[test]
fn structured_joining_keeps_blocks_nodes_and_escaping() {
    assert_eq!(
        run(include_str!("fixtures/concepts/markup-joining.rava")),
        "true\n"
    );
}

#[test]
fn structured_joining_rejects_mixed_types_and_json() {
    for expression in [
        "text\"a\" + \"b\"",
        "\"a\" + text\"b\"",
        "html\"\"\"<p>a</p>\"\"\" + jsx\"\"\"<p>b</p>\"\"\"",
        "json\"\"\"{}\"\"\" + json\"\"\"{}\"\"\"",
    ] {
        let text = format!("def main() ret Bool =\n  let result be {expression}\n  return true\n");
        let source = SourceStore::default()
            .add("mixed.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let errors = rava_compiler::compile(&source).unwrap_err();
        assert!(
            errors.iter().any(|e| e.code == "E_TYPE"),
            "{expression}: {errors:?}"
        );
    }
}
#[test]
fn component_properties_children_and_generics() {
    assert_eq!(
        run(r####"type CardProperties has
  title of String

public def card(properties of CardProperties, children of List of Ui) ret Ui =
  let title be properties.title
  let body be call ui fragment(children: children)
  return jsx"""<section><h1>${title}</h1>${body}</section>"""

def main() ret String =
  return call render ui(value: jsx"""<Card title="Hello"><p>world</p></Card>""")
"####),
        "<section><h1>Hello</h1><p>world</p></section>\n"
    );
}
#[test]
fn markdown_holes_are_data_and_blocks_splice() {
    assert_eq!(
        run(r####"def main() ret String =
  let text be "[attack](javascript:bad) *raw*"
  let block be markdown"""# Header"""
  let doc be markdown"""${block}

Hello ${text}."""
  let converted be call markdown to html(value: doc)
  return when converted
    is perfect with html then
      yield call render html(value: html)
    is imperfect with why then
      yield "bad"
"####),
        "<h1>Header</h1><p>Hello [attack](javascript:bad) *raw*.</p>\n"
    );
}
#[test]
fn private_and_impure_components_and_source_hole_spans() {
    for (body, code) in [
        ("html\"\"\"<script>x</script>\"\"\"", "E_FORMAT"),
        ("html\"\"\"<p>${value}</p>\"\"\"", "E_TYPE"),
        ("markdown\"\"\"${value}\"\"\"", "E_TYPE"),
        ("jsx\"\"\"<p>${value}</p>\"\"\"", "E_TYPE"),
    ] {
        for newline in ["\n", "\r\n", "\r"] {
            let source=format!("def main() ret Unit =\n  # ação 😀\n  let value be 42\n  let document be {body}\n  return unit\n").replace('\n',newline);
            let s = SourceStore::default()
                .add("span.rava", source.as_bytes(), SourceLimit::default())
                .unwrap();
            let errors = rava_compiler::compile(&s).unwrap_err();
            assert_eq!(errors[0].code, code, "{errors:?}");
            if code == "E_TYPE" {
                assert_eq!(
                    errors[0].labels[0].span.range(),
                    source.rfind("value}").unwrap()..source.rfind("value}").unwrap() + 5
                );
            }
        }
    }
}
#[test]
fn code_holes_keep_one_node_and_entities_cannot_spoof_holes() {
    assert_eq!(
        run(r####"def main() ret Outcome of String because FormatIssue =
  let value be "`<&>"
  let doc be markdown"""`before ${value} after`"""
  let html be call markdown to html(value: doc)?
  return perfect with call render html(value: html)
"####),
        "perfect(\"<p><code>before `&lt;&amp;&gt; after</code></p>\")\n"
    );
}

#[test]
fn malformed_components_are_diagnostics() {
    for name in ["C.", "C..Card", ".Card", "C.card"] {
        let source = format!("def main() ret Ui =\n  return jsx\"\"\"<{name}/>\"\"\"\n");
        let source = SourceStore::default()
            .add("bad.rava", source.as_bytes(), SourceLimit::default())
            .unwrap();
        let errors = rava_compiler::compile(&source).unwrap_err();
        assert_eq!(errors[0].code, "E_FORMAT");
    }
}
#[test]
fn exact_html_depth() {
    let body = format!("{}x{}", "<div>".repeat(128), "</div>".repeat(128));
    let source = format!(
        "def main() ret String =\n  return call render html(value: html\"\"\"{body}\"\"\")\n"
    );
    assert_eq!(run(&source), format!("{body}\n"));
    let source = source
        .replace("html\"\"\"", "html\"\"\"<div>")
        .replace("\"\"\")", "</div>\"\"\")");
    let source = SourceStore::default()
        .add("deep.rava", source.as_bytes(), SourceLimit::default())
        .unwrap();
    assert_eq!(
        rava_compiler::compile(&source).unwrap_err()[0].code,
        "E_LIMIT"
    );
}

#[test]
fn generics_captures_constants_and_nested_components() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("markup_source_cases.json")).unwrap();
    assert!(!cases.as_array().unwrap().is_empty());
    for case in cases.as_array().unwrap() {
        assert_eq!(
            run(case["source"].as_str().unwrap()),
            case["expected"].as_str().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn many_code_holes_use_bounded_expression_depth() {
    let body = "${value}".repeat(512);
    let source = format!(
        "def main() ret Outcome of String because FormatIssue =\n  let value be \"x\"\n  let document be markdown\"\"\"`{body}`\"\"\"\n  let html be call markdown to html(value: document)?\n  return perfect with call render html(value: html)\n"
    );
    assert_eq!(
        run(&source),
        format!("perfect(\"<p><code>{}</code></p>\")\n", "x".repeat(512))
    );
}

#[test]
fn empty_inline_holes_remain_empty_after_roundtrip() {
    for context in ["`${value}`", "*${value}*", "**${value}**"] {
        let source = format!(
            "def main() ret Outcome of Bool because FormatIssue =\n  let value be \"\"\n  let document be markdown\"\"\"{context}\"\"\"\n  let again be call parse markdown(from: call render markdown(value: document))?\n  return perfect with (document is again)\n"
        );
        assert_eq!(run(&source), "perfect(true)\n");
    }
}
