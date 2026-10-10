mod support;
use rava_source::{SourceLimit, SourceStore};
fn source(text: &str) -> std::sync::Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add("services.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn run(text: &str) -> String {
    let s = source(text);
    let p = rava_compiler::compile(&s).unwrap_or_else(|e| panic!("{text}\n{e:?}"));
    rava_reference::execute(&p, Default::default())
        .unwrap()
        .output
}
#[test]
fn confidence_outcomes() {
    for (value, expected) in [
        ("0.0", "perfect"),
        ("1.0", "perfect"),
        ("0.333", "perfect"),
        ("-0.1", "OutOfRange"),
        ("1.1", "OutOfRange"),
    ] {
        let got = run(&format!(
            "def main() ret Outcome of Confidence because ConfidenceIssue =\n  return call confidence(from: {value})\n"
        ));
        assert!(got.contains(expected), "{got}");
    }
}
#[test]
fn malformed_decode() {
    assert!(run("def main() ret Outcome of Audio because AudioIssue =\n  return call decode audio(from: call encode utf8(from: \"\"))\n").contains("MalformedMedia"));
}
#[test]
fn seven_signatures_stable() {
    for (name, labels, result) in [
        ("decode audio", vec!["from"], "Outcome<Audio,AudioIssue>"),
        (
            "configure speech",
            vec!["using"],
            "Outcome<SpeechProvider,InitializationIssue>",
        ),
        (
            "configure text",
            vec!["using"],
            "Outcome<TextProvider,InitializationIssue>",
        ),
        (
            "configure mail",
            vec!["using"],
            "Outcome<MailProvider,InitializationIssue>",
        ),
        (
            "transcribe audio",
            vec!["from", "using"],
            "Outcome<Transcript,SpeechIssue>",
        ),
        (
            "summarize text",
            vec!["from", "using"],
            "Outcome<Summary,TextServiceIssue>",
        ),
        (
            "send message",
            vec!["to", "content", "using"],
            "Outcome<DeliveryReport,MailIssue>",
        ),
    ] {
        let p = rava_compiler::catalog::primitive(name).unwrap();
        assert_eq!(p.parameters.iter().map(|p| p.0).collect::<Vec<_>>(), labels);
        assert_eq!(p.result, result);
        assert!(p.available);
    }
}
#[test]
fn public_contracts() {
    let t = rava_core::resources::shape("Transcript").unwrap();
    assert_eq!(
        t.fields,
        &[
            ("content", "Text"),
            ("segments", "List<SpeechSegment>"),
            ("language", "String"),
            ("confidence", "Option<Confidence>"),
            ("provenance", "ServiceProvenance")
        ]
    );
    for name in ["SpeechIssue", "TextServiceIssue", "MailIssue"] {
        let s = rava_core::resources::shape(name).unwrap();
        assert!(s.fields.contains(&("Cancelled", "CommitState")));
        assert!(s.fields.contains(&("RateLimited", "RetryAdvice")));
    }
}
#[test]
fn opaque_source_diagnostics() {
    for text in [
        "def main() ret Audio =\n  return Audio {_bytes: call encode utf8(from: \"\")}\n",
        "def peek(value of Audio) ret Bytes =\n  return value._bytes\n",
    ] {
        let diagnostics = rava_compiler::compile(&source(text)).unwrap_err();
        assert_eq!(diagnostics[0].code, "E_TYPE");
        let label = diagnostics[0].labels.iter().find(|l| l.primary).unwrap();
        let selected = &text[label.span.range()];
        assert!(selected == "Audio" || selected == "_bytes", "{selected}");
    }
}
fn manifest(adapter: &str) -> String {
    format!(
        "[project]\nname='services'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants.speech]\nkind='provider'\noperations=['transcribe']\nendpoints=['https://speech.example.invalid']\ncredential_env='RAVA_TEST_MISSING_CREDENTIAL'\nmaximum_bytes=10000\ntimeout_nanoseconds=1000000\n{adapter}"
    )
}
const ADAPTER: &str = "[adapters.speech]\nimplementation='openai-speech'\nversion='1.0.0'\ngrant='speech'\n[adapters.speech.config]\nmodel='whisper-1'\nlanguage='auto'\ntimestamps=true\ndiarization=false\n";
#[test]
fn package_config_and_binding() {
    use rava_compiler::package::manifest::Manifest;
    let a = Manifest::parse(&source(&manifest(ADAPTER))).unwrap();
    assert_eq!(a.adapter_identities["speech"]["availability"], "executable");
    for invalid in [
        ADAPTER.replace("language='auto'\n", ""),
        ADAPTER.replace("language='auto'", "language='auto'\nunknown=1"),
        ADAPTER.replace("timestamps=true", "timestamps=true\ntimestamps=false"),
        ADAPTER.to_owned()
            + "\n[adapters.second]\nimplementation='absent'\nversion='1'\ngrant='speech'\n",
    ] {
        let d = Manifest::parse(&source(&manifest(&invalid))).unwrap_err();
        assert_eq!(d.code, "E_MANIFEST");
        assert!(d.labels.iter().any(|l| l.primary));
    }
    let empty = Manifest::parse(&source(&manifest(""))).unwrap();
    assert!(empty.adapter_identities.is_empty());
    let unknown = Manifest::parse(&source(&manifest(
        "[adapters.other]\nimplementation='absent'\nversion='1'\ngrant='speech'\n",
    )))
    .unwrap();
    assert_eq!(
        unknown.adapter_identities["other"]["availability"],
        "unavailable"
    );
}

#[test]
fn shared_shape_names_are_unique() {
    let mut names = std::collections::BTreeSet::new();
    for s in rava_core::resources::SHAPES {
        assert!(names.insert(s.name), "{}", s.name);
    }
    assert_eq!(
        rava_core::resources::shape("SafeDiagnostic")
            .unwrap()
            .fields,
        &[("code", "String")]
    );
}
#[test]
fn verified_core_cannot_construct_audio() {
    use rava_core::*;
    let snapshot =
        source("def preserve(bytes of Bytes, audio of Audio) ret Audio =\n  return audio\n");
    let p = rava_compiler::compile(&snapshot).unwrap();
    let mut functions = p.functions().to_vec();
    let f = functions.iter_mut().find(|f| f.name == "preserve").unwrap();
    let audio = f.parameters[1].ty;
    let Type::Record(record) = audio else {
        panic!()
    };
    let bytes = f.parameters[0].register;
    let target = Register(f.registers.len());
    f.registers.push(RegisterInfo {
        ty: audio,
        span: f.span,
        name: None,
    });
    f.blocks[0].instructions.push(Instruction {
        destination: target,
        operation: Operation::ConstructRecord {
            record,
            fields: vec![bytes],
        },
        span: f.span,
    });
    f.blocks[0].terminator = Terminator::Return(target);
    let e = support::reverify(
        &p,
        functions,
        p.records().to_vec(),
        p.variants().to_vec(),
        p.metadata().to_vec(),
    )
    .unwrap_err();
    assert!(e.to_string().contains("private"), "{e}");
}

#[test]
fn builtin_observations_trigger_elaboration() {
    assert_eq!(
        run(
            "def main() ret String =\n  let diagnostic be SafeDiagnostic {code: \"service\"}\n  return diagnostic.code\n"
        ),
        "service\n"
    );
    assert_eq!(
        run(
            "def main() ret Bool =\n  let issue be SpeechIssue.Cancelled with CommitState.Unknown\n  return when issue\n    is SpeechIssue.Cancelled with state then\n      yield true\n    otherwise\n      yield false\n"
        ),
        "true\n"
    );
}

#[test]
fn provider_registration_preserves_temporal_operations() {
    assert_eq!(
        run("def main() ret Bool =\n  return 1 second is 1000000000 nanoseconds\n"),
        "true\n"
    );
    for service in ["speech", "text", "mail"] {
        let ty = match service {
            "speech" => "SpeechProvider",
            "text" => "TextProvider",
            _ => "MailProvider",
        };
        let program=rava_compiler::compile(&source(&format!("def main(using grant of ProviderGrant) ret Outcome of {ty} because InitializationIssue =\n  return call configure {service}(using: grant)\n"))).unwrap();
        assert_eq!(program.functions()[program.entry().unwrap().0].effects, 0);
    }
}
