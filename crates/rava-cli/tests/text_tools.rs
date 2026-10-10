//! Design 72's examples on both engines (Design 72 tests 1 and 14; Design
//! 114, increment 7). The text-tools package admits Rava.String, Rava.Bytes
//! and Rava.Text together and its four programs print their stated outputs;
//! the design's stub package, whose project domains carry the same names
//! without admission, still resolves to its own sources.
#![cfg(unix)]
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

const PACKAGE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/packages/text-tools"
);
const STUBS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/text-tools");

/// A scratch directory, removed afterwards: a package copy or the bundled
/// library the commands use.
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-text-tools-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn library() -> Self {
        let scratch = Self::new();
        rava_stdlib::write_payload(&scratch.0.join("library")).unwrap();
        scratch
    }
    fn copy_of(source: &str) -> Self {
        let scratch = Self::new();
        for entry in fs::read_dir(source).unwrap() {
            let path = entry.unwrap().path();
            fs::copy(&path, scratch.0.join(path.file_name().unwrap())).unwrap();
        }
        scratch
    }
    fn manifest(&self) -> String {
        self.0.join("rava.toml").to_str().unwrap().to_owned()
    }
    fn edit(&self, file: &str, old: &str, new: &str) {
        let path = self.0.join(file);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(old), "{file}: {old}");
        fs::write(path, text.replace(old, new)).unwrap();
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn rava(library: &Scratch, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rava"))
        .args(args)
        .env("RAVA_STANDARD_LIBRARY", library.0.join("library"))
        .output()
        .unwrap()
}
fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The output of `entry` on the reference engine and as a built executable.
fn both(library: &Scratch, manifest: &str, entry: &str) -> [String; 2] {
    ["reference", "run"].map(|engine| {
        success(rava(
            library,
            &[engine, "--manifest", manifest, "--entry", entry],
        ))
    })
}

#[test]
fn the_examples_print_their_stated_outputs_on_both_engines() {
    let library = Scratch::library();
    let manifest = Path::new(PACKAGE).join("rava.toml");
    let manifest = manifest.to_str().unwrap();
    success(rava(&library, &["check", "--manifest", manifest]));
    for (entry, expected) in [
        ("Example1.main", "998\n"),
        (
            "Example2.main",
            "ravalang.org...., no scheme, 0xa9, absent\n",
        ),
        ("Example3.main", "café <malformed>\n"),
        (
            "Example4.main",
            "2: First point.\n\nSecond point.: 1.50 and 2/3\n",
        ),
    ] {
        for output in both(&library, manifest, entry) {
            assert_eq!(output, expected, "{entry}");
        }
    }
    // The third program's two other second chunks.
    for (chunk, expected) in [
        ("[169, 32, 33]", "café !\n"),
        ("[169, 32, 226]", "café truncated\n"),
    ] {
        let copy = Scratch::copy_of(PACKAGE);
        copy.edit("example3.rava", "[169, 32, 255, 33]", chunk);
        for output in both(&library, &copy.manifest(), "Example3.main") {
            assert_eq!(output, expected, "{chunk}");
        }
    }
}

#[test]
fn project_domains_with_the_bundled_names_resolve_to_project_sources() {
    // The design's stub package maps Rava.String, Rava.Bytes and Rava.Text to
    // its own files and admits no bundled module, so those files are checked.
    let library = Scratch::library();
    let copy = Scratch::copy_of(STUBS);
    copy.edit("rava.toml", "language = \"0.1\"", "language = \"0.0.1\"");
    success(rava(&library, &["check", "--manifest", &copy.manifest()]));
}
