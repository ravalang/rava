use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "rava-audio-services-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn run(&self, action: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_rava"))
            .arg(action)
            .arg("--manifest")
            .arg(self.0.join("rava.toml"))
            .args(args)
            .env_remove("RAVA_TEST_MISSING_CREDENTIAL")
            .output()
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn ok(o: Output) -> Output {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    o
}
const SOURCE: &str = r#"domain AudioExample

def carry(value of Audio) ret Audio =
  return value

def main(input reader of FileRead) ret Bool requires [FileRead] =
  let path be when call path(value: "input.audio")
    is perfect with value then
      yield value
    is imperfect with reason then
      return false
  let bytes be when call read file(from: path, using: reader)
    is perfect with value then
      yield value
    is imperfect with reason then
      return false
  return when call decode audio(from: bytes)
    is perfect with value then
      let audio be call carry(value: value)
      let info be call audio info(from: audio)
      let retained be call audio bytes(from: audio)
      yield info.frames is FRAMES and info.rate is 16000 and info.channels is 1 and retained is bytes and info.duration is DURATION nanoseconds
    is imperfect with reason then
      yield false
"#;
const MANIFEST: &str = "[project]\nname='audio'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants.reader]\nkind='file-read'\nroot='.'\nmaximum_bytes=20000000\n[modules]\nAudioExample='app.rava'\n";
#[test]
fn four_codec_families_native_reference() {
    let f = Fixture::new();
    fs::write(f.0.join("rava.toml"), MANIFEST).unwrap();
    for (bytes, frames) in [
        (
            include_bytes!("../../rava-media/tests/fixtures/tone.wav").as_slice(),
            4096,
        ),
        (
            include_bytes!("../../rava-media/tests/fixtures/tone.flac").as_slice(),
            4096,
        ),
        (
            include_bytes!("../../rava-media/tests/fixtures/tone.mp3").as_slice(),
            5760,
        ),
        (
            include_bytes!("../../rava-media/tests/fixtures/tone.m4a").as_slice(),
            5120,
        ),
    ] {
        fs::write(f.0.join("input.audio"), bytes).unwrap();
        fs::write(
            f.0.join("app.rava"),
            SOURCE.replace("FRAMES", &frames.to_string()).replace(
                "DURATION",
                &(frames as u64 * 1_000_000_000 / 16000).to_string(),
            ),
        )
        .unwrap();
        let args = ["--grant", "input=reader"];
        let reference = ok(f.run("reference", &args));
        assert_eq!(reference.stdout, b"true\n");
        let native = ok(f.run("run", &args));
        assert_eq!(native.stdout, reference.stdout);
    }
}
#[test]
fn config_lock_identity_without_credentials() {
    let f = Fixture::new();
    let base = "[project]\nname='services'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants.speech]\nkind='provider'\noperations=['transcribe']\nendpoints=['https://never-resolve.example.invalid']\ncredential_env='RAVA_TEST_MISSING_CREDENTIAL'\nmaximum_bytes=1000\ntimeout_nanoseconds=1000\n[modules]\nApp='app.rava'\n[adapters.speech]\nimplementation='openai-speech'\nversion='1.0.0'\ngrant='speech'\n[adapters.speech.config]\nmodel='whisper-1'\nlanguage='auto'\ntimestamps=true\ndiarization=false\n";
    fs::write(
        f.0.join("app.rava"),
        "domain App\ndef main() ret Int =\n  return 1\n",
    )
    .unwrap();
    fs::write(f.0.join("rava.toml"), base).unwrap();
    ok(f.run("lock", &[]));
    ok(f.run("check", &["--locked"]));
    let lock = fs::read_to_string(f.0.join("rava.lock")).unwrap();
    assert!(lock.contains("configuration_fingerprint"));
    assert!(lock.contains("executable"));
    fs::write(
        f.0.join("rava.toml"),
        base.replace("language='auto'", "language='pt'"),
    )
    .unwrap();
    let stale = f.run("check", &["--locked", "--json"]);
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("E_LOCK_STALE"));
    ok(f.run("lock", &[]));
    assert_ne!(lock, fs::read_to_string(f.0.join("rava.lock")).unwrap());
}

#[test]
fn native_reference_media_limits_and_heap_failure_are_distinct() {
    let f = Fixture::new();
    fs::write(f.0.join("rava.toml"), MANIFEST).unwrap();
    fs::write(
        f.0.join("input.audio"),
        include_bytes!("../../rava-media/tests/fixtures/tone.wav"),
    )
    .unwrap();
    fs::write(
        f.0.join("app.rava"),
        SOURCE
            .replace("FRAMES", "4096")
            .replace("DURATION", "256000000"),
    )
    .unwrap();
    for action in ["reference", "run"] {
        for key in [
            "RAVA_MAX_AUDIO_ENCODED_BYTES",
            "RAVA_MAX_AUDIO_PACKET_BYTES",
            "RAVA_MAX_AUDIO_WORKING_BYTES",
        ] {
            let result = Command::new(env!("CARGO_BIN_EXE_rava"))
                .arg(action)
                .arg("--manifest")
                .arg(f.0.join("rava.toml"))
                .args(["--grant", "input=reader"])
                .env(key, "1")
                .output()
                .unwrap();
            assert_eq!(ok(result).stdout, b"false\n");
        }
        let result = Command::new(env!("CARGO_BIN_EXE_rava"))
            .arg(action)
            .arg("--manifest")
            .arg(f.0.join("rava.toml"))
            .args(["--grant", "input=reader"])
            .env("RAVA_MAX_HEAP_BYTES", "128")
            .output()
            .unwrap();
        assert!(!result.status.success());
    }
}
