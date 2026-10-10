//! Report creation works independently of earlier tests and build directories.
#[path = "support/report.rs"]
mod report;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "rava-format-report-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn report_creates_missing_parent_directories() {
    let directory = Directory::new();
    let path = directory.0.join("fresh/qualification/markup/report.json");
    assert!(!path.parent().unwrap().exists());
    let bytes = br#"[{"status":"passed"}]"#;
    report::write(&path, bytes).unwrap();
    assert_eq!(fs::read(&path).unwrap(), bytes);
}
#[test]
fn concurrent_reports_create_the_same_parent() {
    let directory = Directory::new();
    std::thread::scope(|scope| {
        for index in 0..8 {
            let path = directory.0.join(format!("fresh/shared/{index}.json"));
            scope.spawn(move || report::write(path, index.to_string().as_bytes()).unwrap());
        }
    });
    for index in 0..8 {
        assert_eq!(
            fs::read_to_string(directory.0.join(format!("fresh/shared/{index}.json"))).unwrap(),
            index.to_string()
        );
    }
}
#[test]
fn blocked_report_parent_returns_error_and_preserves_file() {
    let directory = Directory::new();
    let blocked = directory.0.join("blocked");
    fs::write(&blocked, b"preserve").unwrap();
    assert!(report::write(blocked.join("report.json"), b"new").is_err());
    assert_eq!(fs::read(&blocked).unwrap(), b"preserve");
}
