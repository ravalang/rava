//! Rava.Random on both engines (Design 64 section 2; Design 112, WP08): a
//! seeded Generator replays exactly, its counts and seed are checked, and it
//! has no equality and cannot be made from a same-spelled project type.
#![cfg(unix)]
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-random-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        Self { root, bundle }
    }
    fn package(&self, name: &str, source: &str) -> PathBuf {
        let root = self.root.join(name);
        fs::create_dir(&root).unwrap();
        fs::write(root.join("app.rava"), source).unwrap();
        fs::write(
            root.join("rava.toml"),
            "[project]\nname='random'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[standard]\nmodules=['Rava.Random']\n[modules]\nApp='app.rava'\n",
        )
        .unwrap();
        root
    }
    fn rava(&self, action: &str, package: &Path) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_")
                && key != "RAVA_RUNTIME_LIB"
                && key != "RAVA_CLANG"
            {
                command.env_remove(key);
            }
        }
        command
            .arg(action)
            .arg("--manifest")
            .arg(package.join("rava.toml"))
            .env("RAVA_STANDARD_LIBRARY", &self.bundle)
            .output()
            .unwrap()
    }
    /// The program prints `true` on the reference and the native engine.
    fn both(&self, name: &str, source: &str) {
        let package = self.package(name, source);
        for action in ["reference", "run"] {
            let output = self.rava(action, &package);
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                "true\n",
                "{name} {action}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
    /// `rava check` refuses the program with text containing `expected`.
    fn refused(&self, name: &str, source: &str, expected: &str) {
        let package = self.package(name, source);
        let output = self.rava("check", &package);
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.status.success(), "{name}: {text}");
        assert!(text.contains(expected), "{name}: {text}");
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

const SEED: &str = "rava random seed example 32bytes";

/// `body` runs with `generator` bound to the Generator seeded by SEED.
fn seeded(body: &str) -> String {
    format!(
        "domain App\nimport Rava.Random as Random\ndef main() ret Bool =\n  return when call Random.seeded generator(from: call encode utf8(from: \"{SEED}\"))\n    is perfect with generator then\n      yield {body}\n    is imperfect with _ then\n      yield false\n"
    )
}

#[test]
fn a_seeded_generator_replays_and_advances_on_both_engines() {
    let fixture = Fixture::new();
    // The same Generator gives the same bytes; its successor gives the next.
    fixture.both(
        "replay",
        &seeded(
            "when call Random.generate bytes(count: 48, using: generator)\n        is perfect with first then\n          yield when call Random.generate bytes(count: 48, using: generator)\n            is perfect with again then\n              yield when call Random.generate bytes(count: 48, using: first.next)\n                is perfect with later then\n                  yield first.value == again.value and first.value != later.value\n                is imperfect with _ then\n                  yield false\n            is imperfect with _ then\n              yield false\n        is imperfect with _ then\n          yield false",
        ),
    );
    // Zero bytes are empty, and the Generator does not move.
    fixture.both(
        "zero",
        &seeded(
            "when call Random.generate bytes(count: 0, using: generator)\n        is perfect with empty then\n          yield when call Random.generate bytes(count: 8, using: empty.next)\n            is perfect with after then\n              yield when call Random.generate bytes(count: 8, using: generator)\n                is perfect with before then\n                  yield empty.value == call encode utf8(from: \"\") and after.value == before.value\n                is imperfect with _ then\n                  yield false\n            is imperfect with _ then\n              yield false\n        is imperfect with _ then\n          yield false",
        ),
    );
    // A call admits 1,048,576 bytes and refuses one more.
    fixture.both(
        "limits",
        &format!(
            "domain App\nimport Rava.Random as Random\ndef too large refused(generator of Random.Generator) ret Bool =\n  return when call Random.generate bytes(count: 1048577, using: generator)\n    is perfect with _ then\n      yield false\n    is imperfect with issue then\n      yield issue is Random.RandomIssue.TooLarge\ndef maximum admitted(generator of Random.Generator) ret Bool =\n  return when call Random.generate bytes(count: 1048576, using: generator)\n    is perfect with _ then\n      yield true\n    is imperfect with _ then\n      yield false\ndef main() ret Bool =\n  return when call Random.seeded generator(from: call encode utf8(from: \"{SEED}\"))\n    is perfect with generator then\n      yield call too large refused(generator: generator) and call maximum admitted(generator: generator)\n    is imperfect with _ then\n      yield false\n"
        ),
    );
    // Counts 1, 63 and 1 in turn leave the Generator where 65 at once does,
    // across the first block boundary.
    fixture.both(
        "splits",
        &format!(
            "domain App\nimport Rava.Random as Random\ndef advance(generator of Random.Generator, count of Nat) ret Random.Generator =\n  return when call Random.generate bytes(count: count, using: generator)\n    is perfect with generated then\n      yield generated.next\n    is imperfect with _ then\n      yield generator\ndef sample(generator of Random.Generator) ret Bytes =\n  return when call Random.generate bytes(count: 8, using: generator)\n    is perfect with generated then\n      yield generated.value\n    is imperfect with _ then\n      yield call encode utf8(from: \"\")\ndef main() ret Bool =\n  return when call Random.seeded generator(from: call encode utf8(from: \"{SEED}\"))\n    is perfect with generator then\n      yield call sample(generator: call advance(generator: call advance(generator: call advance(generator: generator, count: 1), count: 63), count: 1)) == call sample(generator: call advance(generator: generator, count: 65)) and call sample(generator: call advance(generator: generator, count: 64)) != call sample(generator: call advance(generator: generator, count: 65))\n    is imperfect with _ then\n      yield false\n"
        ),
    );
    // A seed is exactly 32 bytes.
    fixture.both(
        "seeds",
        "domain App\nimport Rava.Random as Random\ndef refused(seed of String) ret Bool =\n  return when call Random.seeded generator(from: call encode utf8(from: seed))\n    is perfect with _ then\n      yield false\n    is imperfect with issue then\n      yield issue is Random.RandomIssue.InvalidSeed\ndef main() ret Bool =\n  return call refused(seed: \"\") and call refused(seed: \"rava random seed example 31byte\") and call refused(seed: \"rava random seed example 33 bytes\")\n",
    );
}

#[test]
fn generators_have_no_equality_and_no_project_stand_in() {
    let fixture = Fixture::new();
    fixture.refused("equality", &seeded("generator == generator"), "Generator");
    fixture.refused(
        "stand-in",
        "domain App\nimport Rava.Random as Random\ntype Generator has\n  seed of Bytes\n  and position of Nat\ndef main() ret Bool =\n  let fake be Generator {seed: call encode utf8(from: \"rava random seed example 32bytes\"), position: 0}\n  return when call Random.generate bytes(count: 1, using: fake)\n    is perfect with _ then\n      yield true\n    is imperfect with _ then\n      yield false\n",
        "Generator",
    );
}
