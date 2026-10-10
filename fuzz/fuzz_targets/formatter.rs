#![no_main]
use libfuzzer_sys::fuzz_target;
use rava_source::{SourceLimit, SourceStore};
use rava_tooling::{FormatOptions, format};

fuzz_target!(|bytes: &[u8]| {
    let mut store = SourceStore::default();
    let Ok(source) = store.add("fuzz.rava", bytes, SourceLimit { max_bytes: 8192 }) else {
        return;
    };
    let Ok(first) = format(&source, FormatOptions::canonical()) else {
        return;
    };
    let next = store
        .add(
            "formatted.rava",
            first.text.as_bytes(),
            SourceLimit { max_bytes: 65536 },
        )
        .unwrap();
    let second = format(&next, FormatOptions::canonical()).unwrap();
    assert_eq!(first.text, second.text);
    let payloads = |source| {
        rava_syntax::lex(source)
            .unwrap()
            .into_iter()
            .filter_map(|token| match token.kind {
                rava_syntax::Kind::Space
                | rava_syntax::Kind::Newline
                | rava_syntax::Kind::Indent
                | rava_syntax::Kind::Dedent
                | rava_syntax::Kind::Eof => None,
                rava_syntax::Kind::Deferred(ref literal) if literal.kind == "jsx" => {
                    // Deferred markup may be malformed while the Rava tokens are valid.
                    // Valid JSX is compared structurally; invalid JSX must retain its bytes.
                    match rava_format::markup::html::parse(&literal.value, true, true, None) {
                        Ok(nodes) => Some(format!("jsx:{}", rava_fuzz::jsx_shape(&nodes))),
                        Err(_) => Some(source.slice(token.span).unwrap().to_owned()),
                    }
                }
                _ => Some(source.slice(token.span).unwrap().to_owned()),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(payloads(&source), payloads(&next));
    assert_eq!(
        rava_compiler::compile(&source).is_ok(),
        rava_compiler::compile(&next).is_ok()
    );
});
