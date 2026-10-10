use super::*;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
struct Fixture(PathBuf, StandardContext);
impl Fixture {
    fn new(standard: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-migration-receipt-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let library = root.join("standard");
        rava_stdlib::write_payload(&library).unwrap();
        fs::write(root.join("rava.toml"), format!("[project]\nname='migration'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[modules]\nApp='app.rava'\n[grants]\n{}",
            if standard { "[standard]\nmodules=['Rava.String']\n" } else { "" })).unwrap();
        fs::write(root.join("app.rava"), "domain App\npublic type Sale has\n  amount of Int\npublic def total(from sale of Sale) ret Int =\n  return sale's amount\ndef main() ret Int =\n  return 42\n").unwrap();
        Self(root, StandardContext::from_root(library))
    }
    fn path(&self) -> PathBuf {
        self.0.join("rava.toml")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn admitted_legacy_projection_preserves_complete_v1_and_v2_values() {
    for standard in [false, true] {
        let f = Fixture::new(standard);
        let original = Package::load_with_context(&f.path(), &f.1).unwrap();
        let ordinary = original.compile(None).unwrap();
        let expected = original.lock_data(&ordinary).unwrap();
        let legacy = capture(&f.path(), &f.1, 4096).unwrap();
        assert!(legacy.package.metadata_bytes() > 4096);
        let program = legacy.package.compile_with_retained(None, 0).unwrap();
        let (actual, receipt) = legacy
            .package
            .legacy_lock_data_with_retained(&program, 0)
            .unwrap();
        assert_eq!(actual, expected);
        assert!(receipt > 0);
        legacy.revalidate(receipt).unwrap();
        fs::write(
            f.0.join("app.rava"),
            "domain App\ndef main() ret Int =\n  return 9\n",
        )
        .unwrap();
        assert!(legacy.revalidate(receipt).is_err());
    }
}

#[test]
fn legacy_capture_and_projection_keep_exact_shared_metadata_boundaries() {
    use crate::package::external::MAX_METADATA_BYTES;
    let f = Fixture::new(false);
    let bytes = fs::read(f.0.join("app.rava")).unwrap();
    let mut low = 0;
    let mut high = MAX_METADATA_BYTES;
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        if capture(&f.path(), &f.1, middle).is_ok() {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let admitted = capture(&f.path(), &f.1, low).unwrap();
    assert!(admitted.package.metadata_bytes() <= MAX_METADATA_BYTES);
    assert_eq!(
        capture(&f.path(), &f.1, low + 1).err().unwrap().diagnostics[0].code,
        "E_LIMIT"
    );
    drop(admitted);
    let legacy = capture(&f.path(), &f.1, 4096).unwrap();
    let program = legacy.package.compile_with_retained(None, 0).unwrap();
    let expected = legacy
        .package
        .legacy_lock_data_with_retained(&program, 0)
        .unwrap()
        .0;
    low = 0;
    high = MAX_METADATA_BYTES;
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        if legacy
            .package
            .legacy_lock_data_with_retained(&program, middle)
            .is_ok()
        {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    assert_eq!(
        legacy
            .package
            .legacy_lock_data_with_retained(&program, low)
            .unwrap()
            .0,
        expected
    );
    let error = legacy
        .package
        .legacy_lock_data_with_retained(&program, low + 1)
        .unwrap_err();
    assert_eq!(error.code, "E_METADATA");
    assert!(
        error
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .any(|fact| {
                matches!(fact.value, rava_source::diagnostic::FactValue::Budget {
            maximum: Some(maximum), observed: Some(observed), ..
        } if observed > maximum)
            })
    );
    assert_eq!(fs::read(f.0.join("app.rava")).unwrap(), bytes);
    legacy.revalidate(0).unwrap();
}
