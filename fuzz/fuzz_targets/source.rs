#![no_main]
use libfuzzer_sys::fuzz_target;
use rava_source::{SourceLimit, SourceStore};

fuzz_target!(|bytes: &[u8]| {
    let _ = rava_diagnostics::native::Table::decode(bytes);
    if let Ok(source) =
        SourceStore::default().add("fuzz.rava", bytes, SourceLimit { max_bytes: 8192 })
    {
        for offset in 0..=source.text().len() {
            if source.text().is_char_boundary(offset) {
                let span = source.span(offset..offset).unwrap();
                assert_eq!(source.slice(span).unwrap(), "");
                source.position(offset).unwrap();
            }
        }
        let _ = rava_syntax::lex(&source);
    }
});
