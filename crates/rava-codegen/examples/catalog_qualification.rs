//! Internal first-catalog qualification through the ordinary verified emitter.
//! See P03-E-CATALOG-QUALIFICATION-HELPER; this executable is built beside the
//! paired release and its physical digest is retained by the capture runner.
use rava_compiler::standard::StandardContext;
use rava_host::source_files::SourceDirectory;
use rava_source::{SourceLimit, SourceStore};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs::OpenOptions, io::Write, path::Path};

const MAX_SOURCE: usize = 64 * 1024;
const MAX_LLVM: usize = 64 * 1024 * 1024;

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn emit(source: &Path, standard: &Path, output: &Path) -> Result<Value, String> {
    rava_stdlib::check_payload(standard).map_err(|e| format!("Standard payload: {e}"))?;
    let parent = source
        .parent()
        .filter(|v| !v.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = source.file_name().ok_or("source needs a file name")?;
    let directory = SourceDirectory::open(parent).map_err(|e| format!("source directory: {e}"))?;
    let input = directory
        .open_regular(Path::new(name))
        .map_err(|e| format!("source file: {e}"))?;
    let snapshot = SourceStore::default()
        .add_reader(
            source.to_string_lossy(),
            input,
            SourceLimit {
                max_bytes: MAX_SOURCE,
            },
        )
        .map_err(|e| format!("source: {e:?}"))?;
    let program =
        rava_compiler::compile_with_context(&snapshot, &StandardContext::from_root(standard))
            .map_err(|e| format!("compiler: {:?}", e.diagnostics))?;
    let llvm = rava_codegen::emit(&program).map_err(|e| format!("native emission: {e:?}"))?;
    if llvm.len() > MAX_LLVM {
        return Err("emitted LLVM exceeds the qualification bound".into());
    }
    let receipt = json!({
        "schema":"rava.catalog-qualification-input", "version":1,
        "target":rava_stdlib::TARGET,
        "release_version":rava_stdlib::TOOLCHAIN_VERSION,
        "language_profile":rava_stdlib::LANGUAGE_PROFILE,
        "compiler":rava_stdlib::COMPILER_DIGEST,
        "core_catalog":rava_stdlib::CORE_CATALOG_DIGEST,
        "private_bridge":rava_stdlib::BRIDGE_DIGEST,
        "expected_standard_bundle_digest":rava_stdlib::BUNDLE_DIGEST,
        "standard_payload_manifest":hash(rava_stdlib::IDENTITY_JSON.as_bytes()),
        "source":{"sha256":hash(snapshot.text().as_bytes()),"bytes":snapshot.text().len()},
        "llvm":{"sha256":hash(llvm.as_bytes()),"bytes":llvm.len()}
    });
    // The capture runner owns and pins the private parent. create_new preserves
    // existing files and leaf symlinks; the runner verifies the published bytes.
    let mut destination = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|e| format!("LLVM destination: {e}"))?;
    destination
        .write_all(llvm.as_bytes())
        .map_err(|e| format!("LLVM output: {e}"))?;
    Ok(receipt)
}

fn main() {
    let arguments: Vec<_> = std::env::args_os().skip(1).take(4).collect();
    if arguments.len() != 3 {
        eprintln!("usage: catalog_qualification SOURCE STANDARD_ROOT NEW_LLVM");
        std::process::exit(2);
    }
    match emit(
        Path::new(&arguments[0]),
        Path::new(&arguments[1]),
        Path::new(&arguments[2]),
    ) {
        Ok(receipt) => println!("{receipt}"),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "rava-catalog-helper-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            rava_stdlib::write_payload(&root.join("standard")).unwrap();
            Self(root)
        }
        fn emit(&self, source: &str) -> Result<Value, String> {
            fs::write(self.0.join("source.rava"), source).unwrap();
            emit(
                &self.0.join("source.rava"),
                &self.0.join("standard"),
                &self.0.join("module.ll"),
            )
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn verified_emission_retains_the_exact_source_and_compiled_identity() {
        let fixture = Fixture::new();
        let source = "def main() ret Int =\n  return 6 times 7\n";
        let receipt = fixture.emit(source).unwrap();
        let llvm = fs::read(fixture.0.join("module.ll")).unwrap();
        assert_eq!(receipt["compiler"], rava_stdlib::COMPILER_DIGEST);
        assert_eq!(
            receipt["standard_payload_manifest"],
            hash(rava_stdlib::IDENTITY_JSON.as_bytes())
        );
        assert_eq!(receipt["source"]["sha256"], hash(source.as_bytes()));
        assert_eq!(receipt["source"]["bytes"], source.len());
        assert_eq!(receipt["llvm"]["sha256"], hash(&llvm));
        assert_eq!(receipt["llvm"]["bytes"], llvm.len());
    }
    #[test]
    fn existing_output_and_leaf_alias_remain_intact() {
        let fixture = Fixture::new();
        let output = fixture.0.join("module.ll");
        fs::write(&output, b"original").unwrap();
        assert!(fixture.emit("def main() ret Int =\n  return 42\n").is_err());
        assert_eq!(fs::read(&output).unwrap(), b"original");
        fs::remove_file(&output).unwrap();
        fs::write(fixture.0.join("target"), b"target").unwrap();
        std::os::unix::fs::symlink("target", &output).unwrap();
        assert!(fixture.emit("def main() ret Int =\n  return 42\n").is_err());
        assert!(output.is_symlink());
        assert_eq!(fs::read(fixture.0.join("target")).unwrap(), b"target");
    }
    #[test]
    fn malformed_and_oversized_sources_create_no_output() {
        let fixture = Fixture::new();
        assert!(
            fixture
                .emit("def main() ret Int =\n  return 6 times\n")
                .is_err()
        );
        assert!(!fixture.0.join("module.ll").exists());
        assert!(fixture.emit(&" ".repeat(MAX_SOURCE + 1)).is_err());
        assert!(!fixture.0.join("module.ll").exists());
    }
    #[test]
    fn changed_standard_payload_rejects_before_emission() {
        let fixture = Fixture::new();
        fs::write(fixture.0.join("standard/catalog.json"), b"changed").unwrap();
        assert!(
            fixture
                .emit("def main() ret Int =\n  return 42\n")
                .unwrap_err()
                .starts_with("Standard payload:")
        );
        assert!(!fixture.0.join("module.ll").exists());
    }
}
