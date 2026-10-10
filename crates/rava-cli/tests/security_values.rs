//! Rava.Security's pure values on both engines (Design 64 sections 1, 2 and
//! 4; Design 112, WP07 increment 6): digests, the exact-length encoded
//! values, strict Ed25519 verification over Rava's frame, and the envelope
//! and record grammars. Signatures are made with the admitted backend and
//! reach the program as launch arguments, since source cannot spell bytes.
#![cfg(unix)]
use ed25519_dalek::Signer;
use rava_compiler::standard::StandardContext;
use rava_core::LanguageProfile;
use rava_host::{Host, IOWorkPolicy, RELEASE_CLEANUP_GRACE};
use rava_source::{SourceLimit, SourceStore};
use std::{
    ffi::OsString,
    fs,
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    process::Command,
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
            "rava-security-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        Self { root, bundle }
    }
    fn compile(
        &self,
        text: &str,
        profile: LanguageProfile,
    ) -> Result<rava_core::VerifiedProgram, rava_compiler::package::PackageError> {
        let source = SourceStore::default()
            .add("security.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        rava_compiler::compile_with_context(
            &source,
            &StandardContext::from_root(&self.bundle).with_profile(profile),
        )
    }
    /// The program's output on the reference engine and as a built executable,
    /// each given `input` as its application arguments.
    fn both(&self, text: &str, input: &[Vec<u8>]) -> [String; 2] {
        let program = self
            .compile(text, LanguageProfile::V0_2)
            .unwrap_or_else(|error| panic!("{text}\n{:#?}", error.diagnostics));
        let mut host = Host::memory();
        host.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
            .unwrap();
        let reference = rava_reference::execute_with_host_and_arguments(
            &program,
            Default::default(),
            host,
            vec![],
            input,
        )
        .unwrap_or_else(|error| panic!("{text}\n{error:?}"))
        .output;
        let profile = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        static BUILDS: AtomicU64 = AtomicU64::new(0);
        let executable = self.root.join(format!(
            "security-program-{}",
            BUILDS.fetch_add(1, Ordering::Relaxed)
        ));
        rava_codegen::build(
            &program,
            &executable,
            &rava_codegen::Toolchain {
                clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
                runtime: profile.join("librava_runtime.a"),
            },
        )
        .unwrap();
        let output = Command::new(&executable)
            .arg("--")
            .args(input.iter().map(|bytes| OsString::from_vec(bytes.clone())))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        [reference, String::from_utf8(output.stdout).unwrap()]
    }
    fn expect(&self, text: &str, input: &[Vec<u8>], expected: &str) {
        for output in self.both(text, input) {
            assert_eq!(output, expected, "{text}");
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// The SecurityIssue case of an outcome, or "ok".
const HELPERS: &str = "def issue(of reason of Security.SecurityIssue) ret String =
  return when reason
    is Security.SecurityIssue.Malformed then
      yield \"malformed\"
    is Security.SecurityIssue.UnsupportedProfile then
      yield \"unsupported\"
    is Security.SecurityIssue.TooLarge then
      yield \"too large\"
    otherwise
      yield \"other\"
def item(of values of List of Bytes, at position of Int) ret Bytes =
  return when values
    is empty then
      yield call encode utf8(from: \"\")
    has first as head and rest as tail then
      yield when position
        is 0 then
          yield head
        otherwise
          yield call item(of: tail, at: position - 1)
";

/// A sealed envelope of profile `version` holding three ciphertext bytes; every
/// byte is ASCII, so source can spell it.
fn sealed(version: u8) -> Vec<u8> {
    [
        b"RVSB".as_slice(),
        &[version],
        &[5; 24],
        &3u64.to_be_bytes(),
        b"abc",
        &[6; 16],
    ]
    .concat()
}

/// A Rava string literal's contents spelling ASCII `bytes`.
fn literal(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("\\u{{{byte:x}}}"))
        .collect()
}

#[test]
fn digests_and_exact_values_round_trip_on_both_engines() {
    let fixture = Fixture::new();
    let text = format!(
        "domain App
import Rava.Security as Security
{HELPERS}def digest(of text of String) ret Outcome of Security.Digest because Security.SecurityIssue =
  return call Security.digest bytes(from: call encode utf8(from: text))
def same(left of String, right of String) ret Bool =
  return when call digest(of: left)
    is perfect with a then
      yield when call digest(of: right)
        is perfect with b then
          yield a == b
        is imperfect with _ then
          yield false
    is imperfect with _ then
      yield false
def round trip(of text of String) ret Bool =
  return when call digest(of: text)
    is perfect with value then
      yield when call Security.read digest(from: call Security.digest content(value: value))
        is perfect with again then
          yield again == value
        is imperfect with _ then
          yield false
    is imperfect with _ then
      yield false
def read(bytes of Bytes) ret List of String =
  let digest be when call Security.read digest(from: bytes)
    is perfect with _ then
      yield \"ok\"
    is imperfect with reason then
      yield call issue(of: reason)
  let authenticator be when call Security.read authenticator(from: bytes)
    is perfect with _ then
      yield \"ok\"
    is imperfect with reason then
      yield call issue(of: reason)
  let signature be when call Security.read signature(from: bytes)
    is perfect with _ then
      yield \"ok\"
    is imperfect with reason then
      yield call issue(of: reason)
  let identifier be when call Security.read identifier(from: bytes)
    is perfect with _ then
      yield \"ok\"
    is imperfect with reason then
      yield call issue(of: reason)
  let record be when call Security.read password record(from: bytes)
    is perfect with _ then
      yield \"ok\"
    is imperfect with reason then
      yield call issue(of: reason)
  let sealed be when call Security.read sealed bytes(from: bytes)
    is perfect with _ then
      yield \"ok\"
    is imperfect with reason then
      yield call issue(of: reason)
  return [digest, authenticator, signature, identifier, record, sealed]
def sealed() ret Bytes =
  return call encode utf8(from: \"{sealed}\")
def future sealed() ret Bytes =
  return call encode utf8(from: \"{future}\")
def main(input of Args.Arguments) ret Pair of (List of Bool) and (List of (List of String)) =
  let values be call Args.argument bytes(from: input)
  let checks be [call round trip(of: \"abc\"), call same(left: \"abc\", right: \"abc\"), call same(left: \"abc\", right: \"abd\")]
  return (checks, [call read(bytes: call item(of: values, at: 0)), call read(bytes: call item(of: values, at: 1)), call read(bytes: call item(of: values, at: 2)), call read(bytes: call item(of: values, at: 3)), call read(bytes: call sealed()), call read(bytes: call item(of: values, at: 4)), call read(bytes: call future sealed())])
",
        sealed = literal(&sealed(1)),
        future = literal(&sealed(2)),
    )
    .replace("import Rava.Security as Security\n", "import Rava.Arguments as Args\nimport Rava.Security as Security\n");
    let record = [b"RVPW".as_slice(), &[1], &[3; 16], &[4; 32]].concat();
    let unsupported = [b"RVPW".as_slice(), &[2], &[3; 48]].concat();
    let row = |at: usize, issue: &str| {
        let cells: Vec<_> = (0..6)
            .map(|i| format!("\"{}\"", if i == at { issue } else { "malformed" }))
            .collect();
        format!("[{}]", cells.join(", "))
    };
    let rows = [
        "[\"ok\", \"ok\", \"malformed\", \"malformed\", \"malformed\", \"malformed\"]".to_string(),
        row(2, "ok"),
        row(3, "ok"),
        row(4, "ok"),
        row(5, "ok"),
        row(4, "unsupported"),
        row(5, "unsupported"),
    ];
    fixture.expect(
        &text,
        &[vec![7; 32], vec![8; 64], vec![9; 16], record, unsupported],
        &format!("([true, true, false], [{}])\n", rows.join(", ")),
    );
}

#[test]
fn signatures_verify_strictly_over_the_frame_on_both_engines() {
    let fixture = Fixture::new();
    // RFC 8032 section 7.1, test 1's key, signing Rava's frame.
    let seed: [u8; 32] = (0..32)
        .map(|i| {
            u8::from_str_radix(
                &"9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60"
                    [2 * i..2 * i + 2],
                16,
            )
            .unwrap()
        })
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let signing = ed25519_dalek::SigningKey::from_bytes(&seed);
    let key = signing.verifying_key().to_bytes().to_vec();
    let frame = |context: &[u8], content: &[u8]| {
        [
            b"RAVA-SECURITY".as_slice(),
            &[0x00, 0x02],
            &(context.len() as u32).to_be_bytes(),
            context,
            &(content.len() as u64).to_be_bytes(),
            content,
        ]
        .concat()
    };
    // Launch arguments cannot hold NUL, so choose content whose signature has none.
    let (content, signature) = (0u32..)
        .map(|n| {
            let content = format!("order {n}").into_bytes();
            let signature = signing
                .sign(&frame(b"orders.v1", &content))
                .to_bytes()
                .to_vec();
            (content, signature)
        })
        .find(|(_, signature)| !signature.contains(&0))
        .unwrap();
    assert!(!key.contains(&0));
    let text = format!(
        "domain App
import Rava.Arguments as Args
import Rava.Security as Security
{HELPERS}def verified(signature of Bytes, content of Bytes, context of Bytes, key of Bytes) ret String =
  return when call Security.read verification key(from: key)
    is imperfect with reason then
      yield call issue(of: reason)
    is perfect with admitted then
      yield when call Security.read signature(from: signature)
        is imperfect with reason then
          yield call issue(of: reason)
        is perfect with parsed then
          yield when call Security.verify signature(value: parsed, for: content, context: context, using: admitted)
            is perfect with valid then
              yield when valid
                is true then
                  yield \"valid\"
                otherwise
                  yield \"invalid\"
            is imperfect with reason then
              yield call issue(of: reason)
def main(input of Args.Arguments) ret List of String =
  let values be call Args.argument bytes(from: input)
  let key be call item(of: values, at: 0)
  let signature be call item(of: values, at: 1)
  let content be call item(of: values, at: 2)
  let context be call item(of: values, at: 3)
  let raw be call item(of: values, at: 4)
  return [call verified(signature: signature, content: content, context: context, key: key), call verified(signature: signature, content: content, context: call encode utf8(from: \"orders.v2\"), key: key), call verified(signature: signature, content: call encode utf8(from: \"other\"), context: context, key: key), call verified(signature: raw, content: content, context: context, key: key), call verified(signature: key, content: content, context: context, key: key), call verified(signature: signature, content: content, context: context, key: signature)]
"
    );
    let raw = signing.sign(&content).to_bytes().to_vec();
    let raw = if raw.contains(&0) { vec![1; 64] } else { raw };
    fixture.expect(
        &text,
        &[key, signature, content, b"orders.v1".to_vec(), raw],
        "[\"valid\", \"invalid\", \"invalid\", \"invalid\", \"malformed\", \"malformed\"]\n",
    );
}

#[test]
fn values_without_equality_cannot_be_compared_and_0_0_1_cannot_import_security() {
    let fixture = Fixture::new();
    for (text, profile) in [
        (
            "domain App\nimport Rava.Security as Security\ndef same(a of Security.Authenticator, b of Security.Authenticator) ret Bool =\n  return a == b\ndef main() ret Int =\n  return 1\n",
            LanguageProfile::V0_2,
        ),
        (
            "domain App\nimport Rava.Security as Security\ndef same(a of Security.PasswordRecord, b of Security.PasswordRecord) ret Bool =\n  return a == b\ndef main() ret Int =\n  return 1\n",
            LanguageProfile::V0_2,
        ),
        (
            "domain App\nimport Rava.Security as Security\ndef main() ret Int =\n  return 1\n",
            LanguageProfile::V0_1,
        ),
    ] {
        assert!(fixture.compile(text, profile).is_err(), "{text}");
    }
}
