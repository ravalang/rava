#![no_main]
use libfuzzer_sys::fuzz_target;
use rava_source::{SourceLimit, SourceStore};

fuzz_target!(|bytes: &[u8]| {
    if let Ok(source) =
        SourceStore::default().add("fuzz.rava", bytes, SourceLimit { max_bytes: 8192 })
    {
        let _ = rava_syntax::parse_recovering(&source);
        let _ = rava_syntax::parse_for_editor(&source);
        if let Ok(program) = rava_compiler::compile(&source) {
            let _ = rava_codegen::emit(&program);
        }
    }
});
