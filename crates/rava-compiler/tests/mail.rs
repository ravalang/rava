use rava_source::{SourceLimit, SourceStore};
fn source(s: &str) -> std::sync::Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add("mail.rava", s.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn compile(s: &str) -> rava_core::VerifiedProgram {
    rava_compiler::compile(&source(s)).unwrap_or_else(|e| panic!("{s}\n{e:?}"))
}
fn run(s: &str) -> String {
    rava_reference::execute(&compile(s), Default::default())
        .unwrap()
        .output
}
#[test]
fn mail_values_compose_and_preserve_accessors() {
    let s = r#"def main() ret Outcome of String because MailIssue =
  let recipient be call recipient(from: "Lina@EXAMPLE.TEST")?
  let attached be call mail attachment(name: "dados.txt", content: call encode utf8(from: "bytes 🦉"), type: "text/plain")?
  let document be call make email(subject: "Relatório", body: text"Texto 🦉", html: present with html"""<p>Texto</p>""", attachments: [attached])?
  let subject be call email subject(from: document)
  let text be call plain text(from: call email text(from: document))
  let attachment_count be call size(of: call email attachments(from: document))
  let html be when call email html(from: document)
    is present with value then
      yield call render html(value: value)
    is absent then
      yield ""
  return perfect with call concatenate(left: call recipient address(from: recipient), right: call concatenate(left: subject, right: call concatenate(left: text, right: html)))
"#;
    assert_eq!(
        run(s),
        "perfect(\"Lina@example.testRelatórioTexto 🦉<p>Texto</p>\")\n"
    );
}
#[test]
fn construction_failures_are_outcomes() {
    for (expr, outcome) in [
        (
            "call recipient(from: \"a\\nb@example.test\")",
            "InvalidRecipient",
        ),
        ("call delivery key(from: \"two words\")", "InvalidDocument"),
        (
            "call make email(subject: \"hello\", body: text\"\", html: absent, attachments: [])",
            "InvalidDocument",
        ),
        (
            "call make email(subject: \"a\\r\\nBcc:x\", body: text\"body\", html: absent, attachments: [])",
            "InvalidDocument",
        ),
        (
            "call mail attachment(name: \"../file\", content: call encode utf8(from: \"\"), type: \"text/plain\")",
            "InvalidDocument",
        ),
    ] {
        let typ = if expr.starts_with("call recipient(") {
            "Recipient"
        } else if expr.starts_with("call delivery") {
            "DeliveryKey"
        } else if expr.starts_with("call mail attachment") {
            "MailAttachment"
        } else {
            "EmailDocument"
        };
        assert!(
            run(&format!(
                "def main() ret Outcome of {typ} because MailIssue =\n  return {expr}\n"
            ))
            .contains(outcome)
        );
    }
}
#[test]
fn mail_effects_types_and_opaque_boundaries() {
    let good = "def deliver(to recipients of List of Recipient, content document of EmailDocument, using provider of MailProvider) ret Outcome of DeliveryReport because MailIssue requires [Network] =\n  return call send message(to: recipients, content: document, using: provider)\n";
    compile(good);
    let no_effect = good.replace(" requires [Network]", "");
    assert_eq!(
        rava_compiler::compile(&source(&no_effect)).unwrap_err()[0].code,
        "E_EFFECT"
    );
    let wrong = good.replace(
        "using provider of MailProvider",
        "using provider of SpeechProvider",
    );
    assert_eq!(
        rava_compiler::compile(&source(&wrong)).unwrap_err()[0].code,
        "E_TYPE"
    );
    let unused = "def f(to recipients of List of Recipient, content document of EmailDocument, using provider of MailProvider) ret Bool requires [Network] =\n  let result be call send message(to: recipients, content: document, using: provider)\n  return true\n";
    assert!(
        rava_compiler::compile(&source(unused))
            .unwrap_err()
            .iter()
            .any(|d| d.code == "E_UNCONSUMED_RESULT")
    );
    for typ in [
        "Recipient",
        "MailAttachment",
        "EmailDocument",
        "DeliveryKey",
    ] {
        let bad = format!("def main() ret {typ} =\n  return {typ} {{}}\n");
        assert_eq!(
            rava_compiler::compile(&source(&bad)).unwrap_err()[0].code,
            "E_TYPE"
        );
    }
    let bad = "def f(from document of EmailDocument) ret Text =\n  return document._body\n";
    assert_eq!(
        rava_compiler::compile(&source(bad)).unwrap_err()[0].code,
        "E_TYPE"
    );
}
#[test]
fn mail_operations_have_verified_core_signatures() {
    for op in rava_core::resources::OPERATIONS
        .iter()
        .filter(|op| (106..=116).contains(&op.code))
    {
        let p = rava_compiler::catalog::primitive(op.name).unwrap();
        assert!(p.available);
        assert_eq!(p.parameters, op.parameters);
        assert_eq!(p.result, op.result);
        assert_eq!(p.effects.contains(&"Network"), op.code >= 115);
        assert_eq!(
            rava_core::CollectionOp::from_code(op.code).unwrap().arity(),
            op.parameters.len()
        );
    }
    assert_eq!(
        rava_core::resources::OPERATIONS
            .iter()
            .filter(|op| (106..=116).contains(&op.code))
            .count(),
        11
    );
}
#[test]
fn email_closures_and_tail_transfers_retain_original_text_and_bytes() {
    let s = r#"def forward(from document of EmailDocument, count n of Int) ret EmailDocument =
  return when n == 0
    is true then
      yield document
    is false then
      yield call forward(from: document, count: n - 1)

def main() ret Outcome of String because MailIssue =
  let a be call mail attachment(name: "file", content: call encode utf8(from: "content"), type: "text/plain")?
  let d be call make email(subject: "subject", body: text"preserved", html: absent, attachments: [a])?
  let capture be function() ret EmailDocument =
    return d
  let last be call forward(from: call capture(), count: 10000)
  return perfect with call plain text(from: call email text(from: last))
"#;
    let p = compile(s);
    let result = rava_reference::execute(
        &p,
        rava_reference::Config {
            heap_bytes: 256 * 1024,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(result.output, "perfect(\"preserved\")\n");
    assert!(result.statistics.maximum_heap_bytes < 256 * 1024);
}
