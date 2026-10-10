//! Pinned primary parser/renderer against the independent official 652 examples.
#[allow(dead_code)]
#[path = "support/commonmark_html.rs"]
mod commonmark_html;
#[allow(dead_code)]
#[path = "support/escape.rs"]
mod escape;
#[path = "support/report.rs"]
mod report;
#[test]
fn complete_commonmark_0312_primary_corpus() {
    let corpus: serde_json::Value =
        serde_json::from_str(include_str!("commonmark-0.31.2.json")).unwrap();
    let mut differences = vec![];
    for e in corpus.as_array().unwrap() {
        let mut html = String::new();
        commonmark_html::push_html(
            &mut html,
            pulldown_cmark::Parser::new_ext(
                e["markdown"].as_str().unwrap(),
                pulldown_cmark::Options::empty(),
            ),
        );
        if html != e["html"].as_str().unwrap() {
            differences.push(serde_json::json!({"example":e["example"],"source":e["markdown"],"expected":e["html"],"actual":html}));
        }
    }
    report::write(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/qualification/m06-markup/primary-differences.json"
        ),
        &serde_json::to_vec_pretty(&differences).unwrap(),
    )
    .unwrap();
    assert_eq!(differences.len(), 1, "{differences:#?}");
    assert_eq!(differences[0]["example"], 175);
    assert_eq!(
        differences[0]["actual"]
            .as_str()
            .unwrap()
            .replace("<li><div>", "<li>\n<div>"),
        differences[0]["expected"].as_str().unwrap()
    );
    assert_eq!(corpus.as_array().unwrap().len(), 652);
}
