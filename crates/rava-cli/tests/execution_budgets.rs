//! Execution budgets with host settings on both engines (Design 75 decision
//! 5). Kernels whose work follows from their inputs
//! have no per-call work maximum; only pairwise scans keep `collection work`;
//! every budget is read at launch, from the environment for a built
//! executable and from the configuration for the reference engine.
#![cfg(unix)]
use rava_compiler::standard::StandardContext;
use rava_core::LanguageProfile;
use rava_source::{SourceLimit, SourceStore};
use std::{
    fs,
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
            "rava-budgets-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        Self { root, bundle }
    }
    fn program(&self, text: &str) -> rava_core::VerifiedProgram {
        let source = SourceStore::default()
            .add("budgets.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        rava_compiler::compile_with_context(
            &source,
            &StandardContext::from_root(&self.bundle).with_profile(LanguageProfile::V0_2),
        )
        .unwrap_or_else(|error| panic!("{text}\n{:#?}", error.diagnostics))
    }
    /// The output, or the failure text, of the reference engine with
    /// `budgets` and of a built executable with `environment`.
    fn both(
        &self,
        text: &str,
        budgets: rava_reference::Budgets,
        environment: &[(&str, &str)],
    ) -> [Result<String, String>; 2] {
        let program = self.program(text);
        let reference = rava_reference::execute(
            &program,
            rava_reference::Config {
                budgets,
                ..Default::default()
            },
        )
        .map(|execution| execution.output)
        .map_err(|error| format!("{error:?}"));
        static BUILDS: AtomicU64 = AtomicU64::new(0);
        let profile = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let executable = self.root.join(format!(
            "budget-program-{}",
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
            .envs(environment.iter().copied())
            .output()
            .unwrap();
        let native = if output.status.success() {
            Ok(String::from_utf8(output.stdout).unwrap())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        };
        [reference, native]
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// `numbers(from: n, into: [])` is `[n, n - 1, …, 1]`, built by appending,
/// with no pairwise work. Lists stay small: building one this way grows
/// faster than quadratically on both engines.
const NUMBERS: &str = "def numbers(from n of Int, into values of List of Int) ret List of Int =
  return when n
    is 0 then
      yield values
    otherwise
      yield call numbers(from: n - 1, into: call append(value: n, to: values))
";

fn budgets() -> rava_reference::Budgets {
    rava_reference::Budgets::default()
}

/// Each engine failed, naming `resource`.
fn refused(results: [Result<String, String>; 2], resource: &str) {
    for result in results {
        let failure = result.expect_err(resource);
        assert!(failure.contains(resource), "{resource}: {failure}");
    }
}

#[test]
fn a_string_of_exactly_the_ceiling_is_counted_on_both_engines() {
    let fixture = Fixture::new();
    // Doubling "a" twenty times gives exactly 1,048,576 bytes; counting it
    // used to stop on the String work maximum (known defect, 25 September).
    let text = "domain App
import Rava.String as Strings
def doubled(text of String, times of Int) ret String =
  return when times
    is 0 then
      yield text
    otherwise
      yield call doubled(text: call concatenate(left: text, right: text), times: times - 1)
def main() ret Nat =
  return call Strings.scalar count(of: call doubled(text: \"a\", times: 20))
";
    for result in fixture.both(text, budgets(), &[]) {
        assert_eq!(result.unwrap(), "1048576\n");
    }
    // The ceiling has a host setting.
    refused(
        fixture.both(
            text,
            rava_reference::Budgets {
                string_bytes: 65_536,
                ..budgets()
            },
            &[("RAVA_MAX_STRING_BYTES", "65536")],
        ),
        "String bytes",
    );
}

#[test]
fn only_pairwise_scans_have_a_collection_work_maximum_on_both_engines() {
    let fixture = Fixture::new();
    let limited = rava_reference::Budgets {
        collection_work: 100,
        ..budgets()
    };
    let environment = [("RAVA_MAX_COLLECTION_WORK", "100")];
    // Making a Set of 30 distinct values compares all 435 pairs. The fault
    // names the operation the program called, at the caller's line.
    let results = fixture.both(
        &format!(
            "domain App\n{NUMBERS}def main() ret Nat =\n  return call size(of: call unique values(in: call numbers(from: 30, into: [])))\n"
        ),
        limited,
        &environment,
    );
    let native = results[1].clone().unwrap_err();
    assert!(
        native.contains("`unique values` exceeds the collection work limit"),
        "{native}"
    );
    refused(results, "collection work");
    // Building and comparing two lists of 100 values takes far more than 100
    // ticks, but it is linear: no maximum applies.
    for result in fixture.both(
        &format!(
            "domain App\n{NUMBERS}def main() ret Bool =\n  return call numbers(from: 100, into: []) == call numbers(from: 100, into: [])\n"
        ),
        limited,
        &environment,
    ) {
        assert_eq!(result.unwrap(), "true\n");
    }
}

#[test]
fn traversal_entries_and_rendering_have_host_settings_on_both_engines() {
    let fixture = Fixture::new();
    let equal = format!(
        "domain App\n{NUMBERS}def main() ret Bool =\n  return call numbers(from: 50, into: []) == call numbers(from: 50, into: [])\n"
    );
    refused(
        fixture.both(
            &equal,
            rava_reference::Budgets {
                traversal_edges: Some(20),
                ..budgets()
            },
            &[("RAVA_MAX_TRAVERSAL_EDGES", "20")],
        ),
        "record traversal edges",
    );
    refused(
        fixture.both(
            &format!(
                "domain App\n{NUMBERS}def main() ret Nat =\n  return call size(of: call unique values(in: call numbers(from: 50, into: [])))\n"
            ),
            rava_reference::Budgets {
                collection_entries: 20,
                ..budgets()
            },
            &[("RAVA_MAX_COLLECTION_ENTRIES", "20")],
        ),
        "collection entries",
    );
    refused(
        fixture.both(
            &format!(
                "domain App\n{NUMBERS}def main() ret List of Int =\n  return call numbers(from: 50, into: [])\n"
            ),
            rava_reference::Budgets {
                render_values: 10,
                ..budgets()
            },
            &[("RAVA_MAX_RENDER_VALUES", "10")],
        ),
        "rendered value count",
    );
    // The defaults admit all of these.
    for result in fixture.both(&equal, budgets(), &[]) {
        assert_eq!(result.unwrap(), "true\n");
    }
}
