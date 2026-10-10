//! Rava.Security's grants, secrets and keys on both engines (Design 64
//! sections 2 to 6; Design 112, WP07 increment 7). The reference engine runs
//! through the launch path that reads a manifest, and through test hosts with
//! fixture entropy and fixed slots; built executables launch with the same
//! manifest and draw entropy from the operating system, so expectations never
//! depend on random values.
#![cfg(unix)]
use rava_compiler::standard::StandardContext;
use rava_core::LanguageProfile;
use rava_host::security::{CreateRecord, EntropyRequest, Purpose, SecretRequest};
use rava_host::{Host, IOWorkPolicy, RELEASE_CLEANUP_GRACE};
use rava_source::{SourceLimit, SourceStore};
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
            "rava-security-keys-{}-{}",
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
            .add("keys.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        rava_compiler::compile_with_context(
            &source,
            &StandardContext::from_root(&self.bundle).with_profile(profile),
        )
    }
    fn program(&self, text: &str) -> rava_core::VerifiedProgram {
        self.compile(text, LanguageProfile::V0_2)
            .unwrap_or_else(|error| panic!("{text}\n{:#?}", error.diagnostics))
    }
    fn executable(&self, program: &rava_core::VerifiedProgram) -> PathBuf {
        static BUILDS: AtomicU64 = AtomicU64::new(0);
        let profile = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let executable = self.root.join(format!(
            "keys-program-{}",
            BUILDS.fetch_add(1, Ordering::Relaxed)
        ));
        rava_codegen::build(
            program,
            &executable,
            &rava_codegen::Toolchain {
                clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
                runtime: profile.join("librava_runtime.a"),
            },
        )
        .unwrap();
        executable
    }
    fn manifest(&self, text: &str) -> PathBuf {
        let path = self.root.join("rava.toml");
        fs::write(&path, text).unwrap();
        path
    }
    fn launch(
        &self,
        executable: &Path,
        manifest: &str,
        mappings: &[&str],
        environment: &[(&str, &str)],
        heap: Option<usize>,
    ) -> Output {
        let mut command = Command::new(executable);
        command.arg("--manifest").arg(self.manifest(manifest));
        for mapping in mappings {
            command.args(["--grant", mapping]);
        }
        for (name, value) in environment {
            command.env(name, value);
        }
        if let Some(heap) = heap {
            command.env("RAVA_MAX_HEAP_BYTES", heap.to_string());
        }
        command.output().unwrap()
    }
    /// The output of a native launch and of the reference engine's launch
    /// path over the same manifest and mappings.
    fn both(
        &self,
        text: &str,
        manifest: &str,
        mappings: &[&str],
        parameters: &[(&str, &str)],
        environment: &[(&str, &str)],
    ) -> [String; 2] {
        let program = self.program(text);
        let output = self.launch(
            &self.executable(&program),
            manifest,
            mappings,
            environment,
            None,
        );
        assert!(
            output.status.success(),
            "{text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let native = String::from_utf8(output.stdout).unwrap();
        let selected = rava_host::launch_selections(
            manifest,
            &self.root,
            &mappings.iter().map(|m| m.to_string()).collect::<Vec<_>>(),
            &parameters
                .iter()
                .map(|(label, ty)| (label.to_string(), ty.to_string()))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let reference = if environment.is_empty() {
            // The reference engine's own launch path, as `rava reference` runs it.
            rava_reference::execute_with_selections_and_arguments(
                &program,
                Default::default(),
                selected,
                &[],
            )
        } else {
            // A test host supplies the slot values the native launch read
            // from its environment.
            let mut host = Host::memory();
            host.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
                .unwrap();
            host.install_fixture_entropy([2; 32]).unwrap();
            let values = environment
                .iter()
                .map(|(name, value)| (name.to_string(), Some(value.as_bytes().to_vec())))
                .collect::<Vec<_>>();
            let grants = host.install_selections_with(selected, &values).unwrap();
            rava_reference::execute_with_host(&program, Default::default(), host, grants)
        }
        .unwrap_or_else(|error| panic!("{text}\n{error:?}"))
        .output;
        [native, reference]
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Issue names shared by the programs.
const HELPERS: &str = "def secret issue(of reason of Security.SecretIssue) ret String =
  return when reason
    is Security.SecretIssue.Denied then
      yield \"denied\"
    is Security.SecretIssue.Missing then
      yield \"missing\"
    is Security.SecretIssue.InvalidMaterial then
      yield \"invalid material\"
    is Security.SecretIssue.TooLarge then
      yield \"too large\"
    is Security.SecretIssue.QuotaExceeded then
      yield \"quota exceeded\"
    is Security.SecretIssue.Busy then
      yield \"busy\"
    is Security.SecretIssue.Cancelled then
      yield \"cancelled\"
def entropy issue(of reason of Security.EntropyIssue) ret String =
  return when reason
    is Security.EntropyIssue.Denied then
      yield \"entropy denied\"
    is Security.EntropyIssue.TooLarge then
      yield \"entropy too large\"
    is Security.EntropyIssue.QuotaExceeded then
      yield \"entropy quota exceeded\"
    is Security.EntropyIssue.Unavailable then
      yield \"entropy unavailable\"
    is Security.EntropyIssue.Cancelled then
      yield \"entropy cancelled\"
def issue(of reason of Security.SecurityIssue) ret String =
  return when reason
    is Security.SecurityIssue.Malformed then
      yield \"malformed\"
    is Security.SecurityIssue.UnsupportedProfile then
      yield \"unsupported\"
    is Security.SecurityIssue.TooLarge then
      yield \"too large\"
    is Security.SecurityIssue.AuthenticationFailed then
      yield \"authentication failed\"
    is Security.SecurityIssue.SecretFailure with cause then
      yield call secret issue(of: cause)
    is Security.SecurityIssue.EntropyFailure with cause then
      yield call entropy issue(of: cause)
    is Security.SecurityIssue.Cancelled then
      yield \"cancelled\"
def checked(result of Outcome of Bool because Security.SecurityIssue) ret String =
  return when result
    is perfect with valid then
      yield when valid
        is true then
          yield \"valid\"
        otherwise
          yield \"invalid\"
    is imperfect with reason then
      yield call issue(of: reason)
";

const KEYS: &str = "def context() ret Bytes =
  return call encode utf8(from: \"orders.v1\")
def verify(signature of Security.Signature, key of Security.VerificationKey, content of Bytes) ret String =
  return call checked(result: call Security.verify signature(value: signature, for: content, context: call context(), using: key))
def verified(signature of Outcome of Security.Signature because Security.SecurityIssue, public of Outcome of Security.VerificationKey because Security.SecurityIssue, content of Bytes) ret String =
  return when public
    is imperfect with reason then
      yield when signature
        is perfect with _ then
          yield call issue(of: reason)
        is imperfect with _ then
          yield call issue(of: reason)
    is perfect with key then
      yield when signature
        is perfect with value then
          yield call verify(signature: value, key: key, content: content)
        is imperfect with reason then
          yield call issue(of: reason)
def signing(using keys of Security.SecretGrant, entropy source of Security.EntropyGrant) ret List of String requires [Random, Secret] =
  return when call Security.new signing key(using: keys, entropy: source)
    is imperfect with reason then
      yield [call issue(of: reason)]
    is perfect with key then
      let content be call encode utf8(from: \"order 7\")
      let signature be call Security.sign bytes(content: content, context: call context(), using: key)
      let public be call Security.verification key(for: key)
      let destroyed be call Security.destroy signing key(value: key)
      yield [call verified(signature: signature, public: public, content: content)]
def opened(result of Outcome of Bytes because Security.SecurityIssue, expected of Bytes) ret String =
  return when result
    is perfect with plaintext then
      yield when plaintext == expected
        is true then
          yield \"opened\"
        otherwise
          yield \"changed\"
    is imperfect with reason then
      yield call issue(of: reason)
def sealing(using keys of Security.SecretGrant, entropy source of Security.EntropyGrant) ret List of String requires [Random, Secret] =
  return when call Security.new encryption key(using: keys, entropy: source)
    is imperfect with reason then
      yield [call issue(of: reason)]
    is perfect with key then
      let content be call encode utf8(from: \"attack at dawn\")
      let sealed be call Security.seal bytes(content: content, context: call context(), using: key, entropy: source)
      let results be when sealed
        is perfect with envelope then
          yield [call opened(result: call Security.open bytes(from: envelope, context: call context(), using: key), expected: content), call opened(result: call Security.open bytes(from: envelope, context: call encode utf8(from: \"orders.v2\"), using: key), expected: content)]
        is imperfect with reason then
          yield [call issue(of: reason)]
      let destroyed be call Security.destroy encryption key(value: key)
      yield results
def authenticating(using keys of Security.SecretGrant, entropy source of Security.EntropyGrant) ret List of String requires [Random, Secret] =
  return when call Security.new authentication key(using: keys, entropy: source)
    is imperfect with reason then
      yield [call issue(of: reason)]
    is perfect with key then
      let content be call encode utf8(from: \"order 7\")
      let tag be call Security.authenticate bytes(content: content, context: call context(), using: key)
      let results be when tag
        is perfect with value then
          yield [call checked(result: call Security.verify authenticator(value: value, for: content, context: call context(), using: key)), call checked(result: call Security.verify authenticator(value: value, for: call encode utf8(from: \"order 8\"), context: call context(), using: key))]
        is imperfect with reason then
          yield [call issue(of: reason)]
      let destroyed be call Security.destroy authentication key(value: key)
      yield results
def main(keys of Security.SecretGrant, source of Security.EntropyGrant) ret List of (List of String) requires [Random, Secret] =
  return [call signing(using: keys, entropy: source), call sealing(using: keys, entropy: source), call authenticating(using: keys, entropy: source)]
";

const KEYS_MANIFEST: &str = "[grants.keys]
kind = \"secret\"
slots = []
create = [{ purpose = \"encryption-key\", uses = [\"seal\", \"open\"] }, { purpose = \"authentication-key\", uses = [\"authenticate\", \"verify-authenticator\"] }, { purpose = \"signing-key\", uses = [\"sign\", \"verification-key\"] }]
maximum_live_handles = 8
maximum_live_bytes = 4096
maximum_operations = 100
maximum_password_operations = 0
maximum_in_flight = 4

[grants.entropy]
kind = \"entropy\"
maximum_bytes = 4096
maximum_calls = 64
";

const KEYS_PARAMETERS: &[(&str, &str)] = &[
    ("keys", "Rava.Security.SecretGrant"),
    ("source", "Rava.Security.EntropyGrant"),
];

fn program(body: &str) -> String {
    format!("domain App\nimport Rava.Security as Security\n{HELPERS}{body}")
}

#[test]
fn generated_keys_sign_seal_and_authenticate_on_both_engines() {
    let fixture = Fixture::new();
    for output in fixture.both(
        &program(KEYS),
        KEYS_MANIFEST,
        &["keys=keys", "source=entropy"],
        KEYS_PARAMETERS,
        &[],
    ) {
        assert_eq!(
            output,
            "[[\"valid\"], [\"opened\", \"authentication failed\"], [\"valid\", \"invalid\"]]\n"
        );
    }
}

#[test]
fn grants_without_the_right_create_record_or_use_are_denied_on_both_engines() {
    let fixture = Fixture::new();
    // Signing keys may not be created; sealing keys may seal but not open;
    // authentication keys may authenticate but not verify.
    let manifest = KEYS_MANIFEST
        .replace(
            ", { purpose = \"signing-key\", uses = [\"sign\", \"verification-key\"] }",
            "",
        )
        .replace("uses = [\"seal\", \"open\"]", "uses = [\"seal\"]")
        .replace(
            "uses = [\"authenticate\", \"verify-authenticator\"]",
            "uses = [\"authenticate\"]",
        );
    for output in fixture.both(
        &program(KEYS),
        &manifest,
        &["keys=keys", "source=entropy"],
        KEYS_PARAMETERS,
        &[],
    ) {
        assert_eq!(
            output,
            "[[\"denied\"], [\"denied\", \"denied\"], [\"denied\", \"denied\"]]\n"
        );
    }
    // An exhausted entropy allowance stops key generation before any work.
    let starved = KEYS_MANIFEST.replace("maximum_bytes = 4096", "maximum_bytes = 40");
    for output in fixture.both(
        &program(KEYS),
        &starved,
        &["keys=keys", "source=entropy"],
        KEYS_PARAMETERS,
        &[],
    ) {
        assert_eq!(
            output,
            "[[\"valid\"], [\"entropy quota exceeded\"], [\"entropy quota exceeded\"]]\n"
        );
    }
}

const ENTROPY: &str = "def thirty two(of result of Outcome of Bytes because Security.EntropyIssue) ret String =
  return when result
    is perfect with bytes then
      yield when call Security.read digest(from: bytes)
        is perfect with _ then
          yield \"32\"
        is imperfect with _ then
          yield \"not 32\"
    is imperfect with reason then
      yield call entropy issue(of: reason)
def outcome(of result of Outcome of Bytes because Security.EntropyIssue) ret String =
  return when result
    is perfect with bytes then
      yield when bytes == call encode utf8(from: \"\")
        is true then
          yield \"0\"
        otherwise
          yield \"bytes\"
    is imperfect with reason then
      yield call entropy issue(of: reason)
def identifiers(using source of Security.EntropyGrant) ret String requires [Random] =
  return when call Security.new identifier(using: source)
    is imperfect with reason then
      yield call entropy issue(of: reason)
    is perfect with first then
      yield when call Security.new identifier(using: source)
        is imperfect with reason then
          yield call entropy issue(of: reason)
        is perfect with second then
          yield when first == second
            is true then
              yield \"repeated\"
            otherwise
              yield when call Security.read identifier(from: call Security.identifier bytes(value: first))
                is perfect with _ then
                  yield \"16\"
                is imperfect with _ then
                  yield \"not 16\"
def main(source of Security.EntropyGrant) ret List of String requires [Random] =
  return [call thirty two(of: call Security.secure bytes(count: 32, using: source)), call outcome(of: call Security.secure bytes(count: 0, using: source)), call outcome(of: call Security.secure bytes(count: 1048577, using: source)), call identifiers(using: source), call outcome(of: call Security.secure bytes(count: 100, using: source)), call outcome(of: call Security.secure bytes(count: 1, using: source))]
";

#[test]
fn entropy_counts_bytes_and_calls_on_both_engines() {
    let fixture = Fixture::new();
    // 32 + 0 + 16 + 16 bytes in four calls (a count above 1 MiB spends
    // nothing), then 100 bytes exceed the allowance of 100, and a fifth call
    // exceeds four calls.
    let manifest = "[grants.entropy]\nkind = \"entropy\"\nmaximum_bytes = 100\nmaximum_calls = 4\n";
    for output in fixture.both(
        &program(ENTROPY),
        manifest,
        &["source=entropy"],
        &[("source", "Rava.Security.EntropyGrant")],
        &[],
    ) {
        assert_eq!(
            output,
            "[\"32\", \"0\", \"entropy too large\", \"16\", \"entropy quota exceeded\", \"entropy quota exceeded\"]\n"
        );
    }
}

const SLOTS: &str = "def exported(of result of Outcome of Bytes because Security.SecretIssue) ret String =
  return when result
    is perfect with bytes then
      yield when bytes == call encode utf8(from: \"hunter2\")
        is true then
          yield \"exported\"
        otherwise
          yield \"changed\"
    is imperfect with reason then
      yield call secret issue(of: reason)
def secret(named name of String, using keys of Security.SecretGrant, export grant of Security.SecretExportGrant) ret String requires [Secret] =
  return when call Security.open secret(named: name, using: keys)
    is imperfect with reason then
      yield call secret issue(of: reason)
    is perfect with value then
      let result be call exported(of: call Security.export secret(value: value, using: grant))
      let destroyed be call Security.destroy secret(value: value)
      yield result
def signing(named name of String, using keys of Security.SecretGrant, export grant of Security.SecretExportGrant) ret String requires [Secret] =
  return when call Security.open signing key(named: name, using: keys)
    is imperfect with reason then
      yield call secret issue(of: reason)
    is perfect with key then
      let result be call exported(of: call Security.export signing key(value: key, using: grant))
      let destroyed be call Security.destroy signing key(value: key)
      yield result
def main(keys of Security.SecretGrant, export of Security.SecretExportGrant) ret List of String requires [Secret] =
  return [call secret(named: \"password\", using: keys, export: export), call secret(named: \"unset\", using: keys, export: export), call signing(named: \"signing\", using: keys, export: export), call signing(named: \"short\", using: keys, export: export), call secret(named: \"signing\", using: keys, export: export), call secret(named: \"nothing\", using: keys, export: export)]
";

const SLOTS_MANIFEST: &str = "[grants.keys]
kind = \"secret\"
slots = [{ name = \"password\", purpose = \"secret\", credential_env = \"RAVA_TEST_SLOT_PASSWORD\", encoding = \"utf8\", uses = [\"export\"] }, { name = \"unset\", purpose = \"secret\", credential_env = \"RAVA_TEST_SLOT_UNSET\", encoding = \"utf8\", uses = [] }, { name = \"signing\", purpose = \"signing-key\", credential_env = \"RAVA_TEST_SLOT_SIGNING\", encoding = \"base64\", uses = [\"sign\"] }, { name = \"short\", purpose = \"signing-key\", credential_env = \"RAVA_TEST_SLOT_SHORT\", encoding = \"base64\", uses = [] }]
create = []
maximum_live_handles = 4
maximum_live_bytes = 4096
maximum_operations = 100
maximum_password_operations = 0
maximum_in_flight = 4

[grants.export]
kind = \"secret-export\"
from = \"keys\"
purposes = [\"secret\"]
maximum_bytes = 64
maximum_calls = 4
";

#[test]
fn slots_resolve_at_launch_and_exports_need_both_authorities_on_both_engines() {
    let fixture = Fixture::new();
    // 32 bytes of base64 and 31 bytes of base64.
    let signing = "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk=";
    let short = "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQ==";
    for output in fixture.both(
        &program(SLOTS),
        SLOTS_MANIFEST,
        &["keys=keys", "export=export"],
        &[
            ("keys", "Rava.Security.SecretGrant"),
            ("export", "Rava.Security.SecretExportGrant"),
        ],
        &[
            ("RAVA_TEST_SLOT_PASSWORD", "hunter2"),
            ("RAVA_TEST_SLOT_SIGNING", signing),
            ("RAVA_TEST_SLOT_SHORT", short),
        ],
    ) {
        // The password exports; the unset slot is Missing; the signing key
        // opens but has no export use; the short key is InvalidMaterial; a
        // key slot opened as a Secret and an unlisted name are Denied.
        assert_eq!(
            output,
            "[\"exported\", \"missing\", \"denied\", \"invalid material\", \"denied\", \"denied\"]\n"
        );
    }
}

const PASSWORDS: &str = "def verified(of password of String, against record of Security.PasswordRecord, using keys of Security.SecretGrant) ret String requires [Secret] =
  return when call Security.protect bytes(value: call encode utf8(from: password), using: keys)
    is imperfect with reason then
      yield call secret issue(of: reason)
    is perfect with secret then
      let result be call checked(result: call Security.verify password(value: secret, against: record))
      let destroyed be call Security.destroy secret(value: secret)
      yield result
def recorded length(of record of Security.PasswordRecord) ret String =
  return when call Security.read password record(from: call Security.password record bytes(value: record))
    is perfect with _ then
      yield \"53\"
    is imperfect with reason then
      yield call issue(of: reason)
def recorded(using keys of Security.SecretGrant, entropy source of Security.EntropyGrant) ret List of String requires [Random, Secret] =
  return when call Security.protect bytes(value: call encode utf8(from: \"correct horse\"), using: keys)
    is imperfect with reason then
      yield [call secret issue(of: reason)]
    is perfect with secret then
      let record be call Security.password record(for: secret, entropy: source)
      let destroyed be call Security.destroy secret(value: secret)
      yield when record
        is imperfect with reason then
          yield [call issue(of: reason)]
        is perfect with value then
          yield [call recorded length(of: value), call verified(of: \"correct horse\", against: value, using: keys), call verified(of: \"battery staple\", against: value, using: keys)]
def main(keys of Security.SecretGrant, source of Security.EntropyGrant) ret List of String requires [Random, Secret] =
  return call recorded(using: keys, entropy: source)
";

const PASSWORDS_MANIFEST: &str = "[grants.keys]
kind = \"secret\"
slots = []
create = [{ purpose = \"secret\", uses = [\"password-record\", \"verify-password\"] }]
maximum_live_handles = 4
maximum_live_bytes = 4096
maximum_operations = 100
maximum_password_operations = 3
maximum_in_flight = 4

[grants.entropy]
kind = \"entropy\"
maximum_bytes = 64
maximum_calls = 4
";

#[test]
fn password_records_derive_and_verify_with_a_large_heap_on_both_engines() {
    let fixture = Fixture::new();
    let program = fixture.program(&program(PASSWORDS));
    let heap = 192 * 1024 * 1024;
    let executable = fixture.executable(&program);
    let mappings = ["keys=keys", "source=entropy"];
    let output = fixture.launch(&executable, PASSWORDS_MANIFEST, &mappings, &[], Some(heap));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected = "[\"53\", \"valid\", \"invalid\"]\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    let selected = rava_host::launch_selections(
        PASSWORDS_MANIFEST,
        &fixture.root,
        &mappings.map(String::from),
        &KEYS_PARAMETERS
            .iter()
            .map(|(label, ty)| (label.to_string(), ty.to_string()))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let reference = rava_reference::execute_with_selections_and_arguments(
        &program,
        rava_reference::Config {
            heap_bytes: heap,
            ..Default::default()
        },
        selected.clone(),
        &[],
    )
    .unwrap();
    assert_eq!(reference.output, expected);
    // The default 64 MiB heap cannot hold the workspace: both engines fault
    // before any derivation.
    let output = fixture.launch(&executable, PASSWORDS_MANIFEST, &mappings, &[], None);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        rava_reference::execute_with_selections_and_arguments(
            &program,
            Default::default(),
            selected,
            &[],
        )
        .is_err()
    );
    // The third derivation exceeds two password operations.
    let limited = PASSWORDS_MANIFEST.replace(
        "maximum_password_operations = 3",
        "maximum_password_operations = 2",
    );
    let output = fixture.launch(&executable, &limited, &mappings, &[], Some(heap));
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "[\"53\", \"valid\", \"quota exceeded\"]\n"
    );
}

#[test]
fn a_memory_host_has_no_entropy_and_a_fixture_host_reproduces_it() {
    let fixture = Fixture::new();
    let program = fixture.program(&program(
        "def main(source of Security.EntropyGrant) ret String requires [Random] =
  return when call Security.secure bytes(count: 4, using: source)
    is perfect with _ then
      yield \"bytes\"
    is imperfect with reason then
      yield call entropy issue(of: reason)
",
    ));
    let run = |fixture_seed: Option<[u8; 32]>| {
        let mut host = Host::memory();
        host.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
            .unwrap();
        if let Some(seed) = fixture_seed {
            host.install_fixture_entropy(seed).unwrap();
        }
        let grant = host
            .entropy_grant(EntropyRequest {
                name: "entropy".into(),
                maximum_bytes: 16,
                maximum_calls: 4,
            })
            .unwrap();
        rava_reference::execute_with_host(&program, Default::default(), host, vec![grant])
            .unwrap()
            .output
    };
    assert_eq!(run(None), "entropy unavailable\n");
    assert_eq!(run(Some([1; 32])), "bytes\n");
}

#[test]
fn a_test_host_installs_fixed_slots_for_the_reference_engine() {
    let fixture = Fixture::new();
    let program = fixture.program(&program(
        "def main(keys of Security.SecretGrant) ret String requires [Secret] =
  return when call Security.open secret(named: \"password\", using: keys)
    is imperfect with reason then
      yield call secret issue(of: reason)
    is perfect with value then
      let destroyed be call Security.destroy secret(value: value)
      yield \"opened\"
",
    ));
    let mut host = Host::memory();
    host.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
        .unwrap();
    let grant = host
        .secret_grant_with(
            SecretRequest {
                name: "keys".into(),
                slots: vec![rava_host::security::SecretSlot {
                    name: "password".into(),
                    purpose: Purpose::Secret,
                    credential_env: "PASSWORD".into(),
                    encoding: rava_host::security::Encoding::Utf8,
                    uses: vec![],
                }],
                create: Vec::<CreateRecord>::new(),
                maximum_live_handles: 1,
                maximum_live_bytes: 64,
                maximum_operations: 4,
                maximum_password_operations: 0,
                maximum_in_flight: 1,
            },
            &[("PASSWORD".into(), Some(b"hunter2".to_vec()))],
        )
        .unwrap();
    let result =
        rava_reference::execute_with_host(&program, Default::default(), host, vec![grant]).unwrap();
    assert_eq!(result.output, "opened\n");
}

#[test]
fn keys_are_affine_grants_cannot_be_forged_and_0_0_1_cannot_import_them() {
    let fixture = Fixture::new();
    let header = "domain App\nimport Rava.Security as Security\n";
    let generate = "def main(keys of Security.SecretGrant, source of Security.EntropyGrant) ret Bool requires [Random, Secret] =\n  return when call Security.new signing key(using: keys, entropy: source)\n    is imperfect with _ then\n      yield false\n    is perfect with key then\n";
    for body in [
        // A key that is never destroyed.
        format!("{generate}      yield true\n"),
        // A key destroyed twice.
        format!(
            "{generate}      let once be call Security.destroy signing key(value: key)\n      let twice be call Security.destroy signing key(value: key)\n      yield true\n"
        ),
        // A key used after it was destroyed.
        format!(
            "{generate}      let once be call Security.destroy signing key(value: key)\n      let public be call Security.verification key(for: key)\n      yield true\n"
        ),
        // Keys have no equality.
        format!(
            "{generate}      let same be key == key\n      let once be call Security.destroy signing key(value: key)\n      yield same\n"
        ),
        // A key cannot be forged from its handle, nor a grant from its storage.
        "def main() ret Bool requires [Secret] =\n  let key be Security.SigningKey {handle: 1}\n  let once be call Security.destroy signing key(value: key)\n  return true\n".into(),
        "def main() ret Bool requires [Random] =\n  let grant be Security.EntropyGrant {_storage: 0}\n  return true\n".into(),
        // A Secret operation needs its effect.
        "def main(source of Security.EntropyGrant) ret Bool =\n  return when call Security.new identifier(using: source)\n    is perfect with _ then\n      yield true\n    is imperfect with _ then\n      yield false\n".into(),
    ] {
        let text = format!("{header}{body}");
        assert!(
            fixture.compile(&text, LanguageProfile::V0_2).is_err(),
            "{text}"
        );
    }
    let text = format!(
        "{header}{generate}      let once be call Security.destroy signing key(value: key)\n      yield true\n"
    );
    assert!(
        fixture.compile(&text, LanguageProfile::V0_2).is_ok(),
        "{text}"
    );
    assert!(fixture.compile(&text, LanguageProfile::V0_1).is_err());
}

#[test]
fn keys_cannot_leave_their_task() {
    let fixture = Fixture::new();
    let header = "domain App\nimport Rava.IO as IO\nimport Rava.Security as Security\nimport Rava.Work as Work\n";
    let all =
        "[FileRead, FileWrite, Network, Clock, Random, Console, State, Task, Environment, Secret]";
    // A worker's result crosses back to the caller's task, so it cannot be a key.
    let body = format!(
        "def keep(ports of Work.Ports of (Int)) ret Outcome of Security.SigningKey because Unit requires {all} =\n  let receipt be call Work.close ports(ports: ports)\n  return imperfect with ()\ndef main(authority of TaskAuthority) ret Int requires {all} =\n  let plan be Work.WorkerPlan {{sends: [], receives: [], work: function keep}}\n  return when call Work.run workers(in: [plan], channels: [], maximum: 1, wait: IO.Wait.Unbounded, using: authority)\n    is perfect with _ then\n      yield 1\n    is imperfect with _ then\n      yield 0\n"
    );
    let text = format!("{header}{body}");
    let error = fixture.compile(&text, LanguageProfile::V0_2).unwrap_err();
    assert_eq!(
        error.diagnostics[0].code, "E_RESOURCE",
        "{text}\n{:?}",
        error.diagnostics
    );
}
