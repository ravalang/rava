//! Optional per-program evidence for the fixed task qualification run.
use std::{fs::OpenOptions, io::Write, sync::Mutex};
static OUTPUT: Mutex<()> = Mutex::new(());
pub fn record(source: &str, engine: &str, output: &[u8]) {
    assert_eq!(output, b"true\n", "task program expected true");
    if let Ok(path) = std::env::var("RAVA_TASK_EVIDENCE") {
        let _guard = OUTPUT.lock().unwrap();
        let row = serde_json::json!({"case":std::thread::current().name().unwrap_or("unknown"),"engine":engine,"source_sha256":rava_host::hash(source.as_bytes()),"output":"true\n","status":"passed"});
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        writeln!(file, "{row}").unwrap();
    }
}
