//! `rava native plan | qualify | admit`.
//!
//! `plan` shows each native recipe's exact execution plan. `qualify` runs the
//! qualification campaign: it records each adapter's campaign, writes the
//! qualification inputs, runs each build under `native-host-v1`, then the
//! composition and its conformance suite, and writes the evidence record.
//! `admit` writes Admissions from that evidence and selects them in the host
//! policy. Ordinary commands never read qualification records.
use super::*;
use rava_compiler::package::{
    HostSession, Package,
    adapters::AdapterDerivation,
    native::{self as package_native, NativeDeclaration, NativeRecipe},
};
use rava_host::native_build::{
    BuildRequest, InputSources, identity::OutputRoot, run_build, trust_root::TrustRoot,
};
use rava_source::{configuration::NativeComposition, native::*, package_identity::Digest};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Plan,
    Qualify,
    Admit,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Options {
    pub action: Action,
    pub manifest: Option<PathBuf>,
    pub toolchain: Option<PathBuf>,
    pub configuration: Option<String>,
    pub native_policy: Option<PathBuf>,
    pub output: Option<PathBuf>,
    pub output_root: Option<PathBuf>,
    pub evidence: Option<PathBuf>,
    pub maintainer: Option<String>,
    pub reviewer: Option<String>,
    pub state: Option<AdmissionState>,
    pub json: bool,
}

pub fn parse(args: &[OsString]) -> Result<Options, UsageError> {
    let action = match args.get(1).and_then(|a| a.to_str()) {
        Some("plan") => Action::Plan,
        Some("qualify") => Action::Qualify,
        Some("admit") => Action::Admit,
        _ => return Err(UsageProblem::UnknownCommand("native".into()).into()),
    };
    let mut options = Options {
        action,
        manifest: None,
        toolchain: None,
        configuration: None,
        native_policy: None,
        output: None,
        output_root: None,
        evidence: None,
        maintainer: None,
        reviewer: None,
        state: None,
        json: false,
    };
    let mut index = 2;
    while index < args.len() {
        let flag = args[index].to_str().unwrap_or("");
        if flag == "--json" {
            options.json = true;
            index += 1;
            continue;
        }
        let value = args.get(index + 1).cloned().ok_or_else(|| {
            UsageError::from(UsageProblem::UnknownCommand(format!(
                "native {flag} needs a value"
            )))
        })?;
        let text = || value.to_str().map(str::to_string);
        match flag {
            "--manifest" => options.manifest = Some(PathBuf::from(&value)),
            "--toolchain" => options.toolchain = Some(PathBuf::from(&value)),
            "--configuration" => options.configuration = text(),
            "--native-policy" => options.native_policy = Some(PathBuf::from(&value)),
            "--output" => options.output = Some(PathBuf::from(&value)),
            "--output-root" => options.output_root = Some(PathBuf::from(&value)),
            "--evidence" => options.evidence = Some(PathBuf::from(&value)),
            "--maintainer" => options.maintainer = text(),
            "--reviewer" => options.reviewer = text(),
            "--state" => {
                options.state = Some(match value.to_str() {
                    Some("admitted") => AdmissionState::Admitted,
                    Some("suspended") => AdmissionState::Suspended,
                    Some("retired") => AdmissionState::Retired,
                    _ => {
                        return Err(UsageError::choice(
                            "--state",
                            &["admitted", "suspended", "retired"],
                        ));
                    }
                })
            }
            _ => return Err(UsageProblem::UnknownCommand(format!("native {flag}")).into()),
        }
        index += 2;
    }
    Ok(options)
}

struct Failure(String);
impl From<NativeError> for Failure {
    fn from(error: NativeError) -> Self {
        Self(format!("{}: {}", error.reason.as_str(), error.detail))
    }
}
fn missing(flag: &str) -> Failure {
    Failure(format!("rava native needs {flag}"))
}

fn now() -> Timestamp {
    Timestamp::from_seconds(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    )
}

/// The host's composition as the configuration names it.
fn composition(trust: &TrustRoot) -> Result<NativeComposition, Failure> {
    let tools = trust.host_tools()?;
    let pairs: Vec<(String, Digest)> = tools
        .tools
        .iter()
        .map(|tool| (tool.key.clone(), tool.inventory.clone()))
        .collect();
    let array: [(String, Digest); 4] = pairs
        .try_into()
        .map_err(|_| Failure("the host must provide exactly four native tools".into()))?;
    NativeComposition::new(
        array,
        tools.rust_toolchain.inventory.clone(),
        tools.sdk.inventory.clone(),
    )
    .map_err(|error| Failure(format!("{error:?}")))
}

struct Prepared {
    trust: TrustRoot,
    package: Package,
    lock: Vec<u8>,
    declarations: Vec<NativeDeclaration>,
    /// Each adapter's derived Descriptor (Design 111, decision 2).
    derivations: Vec<AdapterDerivation>,
    tools: BTreeMap<String, Digest>,
}

/// What composition and admission need from a loaded native package.
#[derive(Clone, Copy)]
struct Adapters<'a> {
    trust: &'a TrustRoot,
    package: &'a Package,
    declarations: &'a [NativeDeclaration],
    derivations: &'a [AdapterDerivation],
}
impl Prepared {
    fn adapters(&self) -> Adapters<'_> {
        Adapters {
            trust: &self.trust,
            package: &self.package,
            declarations: &self.declarations,
            derivations: &self.derivations,
        }
    }
}

fn prepare(
    options: &Options,
    standard: &rava_compiler::standard::StandardContext,
) -> Result<Prepared, Failure> {
    let policy = options
        .native_policy
        .as_ref()
        .ok_or_else(|| missing("--native-policy"))?;
    let manifest = options
        .manifest
        .as_ref()
        .ok_or_else(|| missing("--manifest"))?;
    let toolchain = options
        .toolchain
        .as_ref()
        .ok_or_else(|| missing("--toolchain"))?;
    let trust = TrustRoot::open(policy)?;
    let composition = composition(&trust)?;
    let session = HostSession::open(toolchain, 0).map_err(|d| Failure(d.message.to_string()))?;
    let (package, lock) = session
        .native_package(
            manifest,
            options.configuration.as_deref(),
            standard,
            0,
            &composition,
        )
        .map_err(|error| {
            report_all(
                &rava_diagnostics::Sources::new(error.sources.iter().map(|s| s.as_ref())),
                &error.diagnostics,
                options.json,
            );
            Failure(
                error
                    .diagnostics
                    .first()
                    .map_or("the package did not load".into(), |d| d.message.to_string()),
            )
        })?;
    let declarations =
        package_native::declarations(&package).map_err(|d| Failure(d.message.to_string()))?;
    let derivations = package.adapter_derivations().map_err(|diagnostics| {
        let sources = package.sources();
        report_all(
            &rava_diagnostics::Sources::new(sources.iter().map(|s| s.as_ref())),
            &diagnostics,
            options.json,
        );
        Failure("the native declarations or their Rava wrappers have errors".into())
    })?;
    let tools = trust.host_tools()?.plan_tools();
    Ok(Prepared {
        trust,
        package,
        lock,
        declarations,
        derivations,
        tools,
    })
}

fn plans(
    prepared: &Prepared,
) -> Result<Vec<(&NativeDeclaration, &NativeRecipe, ExecutablePlan, Digest)>, Failure> {
    let mut result = Vec::new();
    for declaration in &prepared.declarations {
        for recipe in &declaration.recipes {
            let (plan, digest) =
                package_native::plan(&prepared.package, declaration, recipe, &prepared.tools)
                    .map_err(|d| Failure(d.message.to_string()))?;
            result.push((declaration, recipe, plan, digest));
        }
    }
    Ok(result)
}

fn step_summary(step: &ExpandedStep) -> serde_json::Value {
    let argv: Vec<String> = step
        .argv
        .iter()
        .map(|argument| match argument {
            ExpandedArgument::Literal(text) => text.clone(),
            ExpandedArgument::Input(input) => input.path().to_string(),
            ExpandedArgument::Output(path) => path.clone(),
            ExpandedArgument::Tool(tool) => format!("<{}>", tool.key),
            ExpandedArgument::GeneratedBindings(_) => "<generated bindings>".into(),
        })
        .collect();
    json!({"key": step.key, "tool": step.tool.key, "tool_inventory": step.tool.digest.as_str(),
           "after": step.after, "arguments": argv, "cargo": step.cargo.is_some()})
}

fn emit(value: serde_json::Value, human: String, json_output: bool) -> u8 {
    let text = if json_output {
        format!("{value}\n")
    } else {
        human
    };
    if write_stdout(&text).is_ok() { 0 } else { 74 }
}

pub fn execute(options: Options, standard: &rava_compiler::standard::StandardContext) -> u8 {
    let json_output = options.json;
    let result = match options.action {
        Action::Plan => plan_command(&options, standard),
        Action::Qualify => qualify_command(&options, standard),
        Action::Admit => admit_command(&options, standard),
    };
    match result {
        Ok((value, human)) => emit(value, human, json_output),
        Err(Failure(detail)) => {
            let value = json!({"success": false, "error": detail});
            let _ = emit(value, format!("error: {detail}\n"), json_output);
            1
        }
    }
}

type Report = (serde_json::Value, String);

fn plan_command(
    options: &Options,
    standard: &rava_compiler::standard::StandardContext,
) -> Result<Report, Failure> {
    let prepared = prepare(options, standard)?;
    let mut rows = Vec::new();
    let mut human = String::new();
    let mut adapters = Vec::new();
    for derivation in &prepared.derivations {
        // With --output, the descriptor and the generated bindings the adapter
        // crate implements (Design 61 section 4).
        if let Some(directory) = &options.output {
            let write = |relative: String, bytes: &[u8]| -> Result<(), Failure> {
                let path = directory.join(relative);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| Failure(e.to_string()))?;
                }
                std::fs::write(&path, bytes).map_err(|e| Failure(e.to_string()))
            };
            let (bytes, _) = derivation.descriptor.encode()?;
            write(
                format!("descriptors/{}.json", derivation.digest.as_str()),
                &bytes,
            )?;
            let generated = rava_host::native_build::bindings::bindings(
                &derivation.descriptor,
                &derivation.representations,
            )?;
            let key = &derivation.descriptor.adapter_key;
            write(
                format!("bindings/{key}/Cargo.toml"),
                generated.manifest.as_bytes(),
            )?;
            write(
                format!("bindings/{key}/src/lib.rs"),
                generated.source.as_bytes(),
            )?;
        }
        human.push_str(&format!(
            "{}: adapter {} descriptor {}\n",
            derivation.path,
            derivation.descriptor.adapter_key,
            derivation.digest.as_str()
        ));
        for operation in &derivation.descriptor.operations {
            human.push_str(&format!(
                "  {} ({}): representation {}\n",
                operation.key,
                operation.bridge_binding,
                operation.representation.as_str()
            ));
        }
        adapters.push(json!({"declaration": derivation.path,
            "adapter": derivation.descriptor.adapter_key,
            "descriptor_digest": derivation.digest.as_str(),
            "operations": derivation.descriptor.operations.iter().map(|operation| json!({
                "key": operation.key, "bridge_binding": operation.bridge_binding,
                "representation": operation.representation.as_str()})).collect::<Vec<_>>()}));
    }
    for (declaration, recipe, plan, digest) in plans(&prepared)? {
        if let Some(directory) = &options.output {
            std::fs::create_dir_all(directory).map_err(|e| Failure(e.to_string()))?;
            let (bytes, _) = plan.encode()?;
            let path = directory.join(format!("{}.json", digest.as_str()));
            if !path.exists() {
                std::fs::write(&path, bytes).map_err(|e| Failure(e.to_string()))?;
            }
        }
        human.push_str(&format!(
            "{} {}: plan {}\n",
            declaration.path,
            recipe.path,
            digest.as_str()
        ));
        for step in &plan.steps {
            human.push_str(&format!(
                "  {} ({}): {}\n",
                step.key,
                step.tool.key,
                step_summary(step)["arguments"]
            ));
        }
        rows.push(
            json!({"declaration": declaration.path, "recipe": recipe.path,
            "recipe_digest": recipe.digest.as_str(), "plan_digest": digest.as_str(),
            "steps": plan.steps.iter().map(step_summary).collect::<Vec<_>>(),
            "limits": plan.limits}),
        );
    }
    Ok((
        json!({"success": true, "adapters": adapters, "plans": rows}),
        human,
    ))
}

/// The digest of a declaration's recipes, which its QualificationCampaign
/// binds as its build plan: the sorted recipe digests (none for a pure-Rust
/// adapter, whose crate builds in the composition).
fn build_plans(declaration: &NativeDeclaration) -> Result<Digest, Failure> {
    let mut recipes: Vec<&str> = declaration
        .recipes
        .iter()
        .map(|recipe| recipe.digest.as_str())
        .collect();
    recipes.sort_unstable();
    Ok(encode_with_digest(
        &json!({"schema": "rava.native.adapter-build-plans", "version": 1, "recipes": recipes}),
        1 << 20,
    )?
    .1)
}

fn derivation<'a>(
    adapters: Adapters<'a>,
    declaration: &NativeDeclaration,
) -> Result<&'a AdapterDerivation, Failure> {
    adapters
        .derivations
        .iter()
        .find(|d| d.path == declaration.path && d.root == declaration.root)
        .ok_or_else(|| {
            Failure(format!(
                "declaration {} has no derived descriptor",
                declaration.path
            ))
        })
}

/// The QualificationCampaign of one adapter: the derived Descriptor, the
/// native closure, the declaration's recipes, the toolchain and the harness.
fn campaign_record(
    prepared: &Prepared,
    declaration: &NativeDeclaration,
) -> Result<QualificationCampaign, Failure> {
    let configuration = prepared
        .package
        .configuration()
        .ok_or_else(|| Failure("the package has no configuration".into()))?;
    let harness = std::env::current_exe()
        .and_then(std::fs::read)
        .map(|bytes| digest_bytes(&bytes))
        .map_err(|e| Failure(format!("cannot identify the qualification harness: {e}")))?;
    Ok(QualificationCampaign {
        schema: QUALIFICATION_CAMPAIGN_SCHEMA.into(),
        version: 1,
        descriptor_digest: derivation(prepared.adapters(), declaration)?.digest.clone(),
        native_closure_digest: declaration.closure.clone(),
        targets: vec![configuration.record().target.clone()],
        engines: vec!["native".into(), "reference".into()],
        toolchain_digest: configuration.digest().clone(),
        build_plan: build_plans(declaration)?,
        harness_digest: harness,
    })
}

/// The composition of every adapter in the package, each under `bases[i]`
/// (its QualificationCampaign or Admission digest).
fn composition_adapters(
    view: Adapters<'_>,
    bases: &[Digest],
) -> Result<Vec<rava_host::native_build::composition::CompositionAdapter>, Failure> {
    let mut adapters = Vec::with_capacity(view.declarations.len());
    for (declaration, basis) in view.declarations.iter().zip(bases) {
        let derived = derivation(view, declaration)?;
        let crate_directory =
            rava_compiler::package::adapters::adapter_crate(declaration).map_err(Failure)?;
        let prefix = if crate_directory.is_empty() {
            String::new()
        } else {
            format!("{crate_directory}/")
        };
        let files: BTreeMap<String, FileIdentity> = declaration
            .own
            .iter()
            .filter(|(path, _)| path.starts_with(&prefix))
            .map(|(path, file)| (path.clone(), file.clone()))
            .collect();
        adapters.push(rava_host::native_build::composition::CompositionAdapter {
            owner: declaration.owner.clone(),
            descriptor: derived.descriptor.clone(),
            descriptor_digest: derived.digest.clone(),
            representations: derived.representations.clone(),
            basis: basis.clone(),
            native_closure: declaration.closure.clone(),
            prerequisites: declaration.prerequisites.clone(),
            root: declaration.root.clone(),
            crate_directory,
            files,
        });
    }
    Ok(adapters)
}

/// Generate and plan the package's composition in a fresh directory under
/// the output root.
fn adapter_composition(
    view: Adapters<'_>,
    adapters: &[rava_host::native_build::composition::CompositionAdapter],
    qualification: bool,
    directory_root: &Path,
    name: &str,
) -> Result<
    (
        Digest,
        rava_host::native_build::composition::PreparedComposition,
        PathBuf,
    ),
    Failure,
> {
    let configuration = view
        .package
        .configuration()
        .ok_or_else(|| Failure("the package has no configuration".into()))?;
    let target = configuration.record().target.clone();
    let digest =
        rava_host::native_build::composition::adapter_set_digest(adapters, &target, qualification)?;
    let directory = directory_root
        .join("compositions")
        .join(format!("{}-{name}", digest.as_str()));
    if let Some(parent) = directory.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Failure(e.to_string()))?;
    }
    let prepared_composition = rava_host::native_build::composition::prepare(
        &rava_host::native_build::composition::CompositionRequest {
            trust: view.trust,
            digest: &digest,
            qualification,
            configuration_digest: configuration.digest(),
            target: &target,
            release: configuration.record().profile
                == rava_source::configuration::BuildProfile::Release,
            adapters,
            directory: &directory,
        },
    )?;
    Ok((digest, prepared_composition, directory))
}

/// Design 61 N16: no adapter runs native code before the program's entry, so
/// a composed runtime whose objects register initializers is refused.
fn refuse_initializers(archive: &Path) -> Result<(), Failure> {
    let bytes = std::fs::read(archive)
        .map_err(|e| Failure(format!("cannot read the composed runtime archive: {e}")))?;
    let members = rava_host::native_build::initializer_members(&bytes);
    if members.is_empty() {
        return Ok(());
    }
    Err(Failure(format!(
        "native_contract: the composed runtime runs code before the program starts ({}); an adapter may not register initializers",
        members.join(", ")
    )))
}

/// Bind a compiled program to a composed adapter set.
fn bind_adapters(
    package: &Package,
    program: rava_core::VerifiedProgram,
    set: &Digest,
    qualification: bool,
) -> Result<rava_core::VerifiedProgram, String> {
    let layouts = package
        .adapter_layouts()
        .map_err(|d| d.message.to_string())?;
    let table = program
        .adapter_table(set.as_str().to_string(), qualification, layouts)
        .map_err(|e| e.to_string())?;
    program.with_adapters(table).map_err(|e| e.to_string())
}

fn first(diagnostics: Vec<rava_source::Diagnostic>) -> String {
    diagnostics
        .first()
        .map_or_else(|| "no diagnostic".into(), |d| d.message.to_string())
}

/// The adapter package's conformance suite (Design 111, decision 7): each
/// `@test` function is compiled as an ordinary entry, bound to the composed
/// adapter set, and run on both engines; each must print `true` on both.
/// Native executables link the composed archive with the host's verified `cc`.
fn conformance(
    package: &Package,
    trust: &TrustRoot,
    set: &Digest,
    archive: &Path,
    runner: &Path,
    scratch: &Path,
) -> Result<Vec<ConformanceResult>, Failure> {
    use rava_compiler::metadata::{self, View};
    let checked = metadata::checked_package(package, View::Local).map_err(|d| {
        Failure(format!(
            "the adapter package has no checked metadata: {}",
            first(d)
        ))
    })?;
    let export = rava_tooling::metadata::export::assemble(&checked, View::Local)
        .map_err(|d| Failure(format!("the adapter package has no export: {}", first(d))))?;
    let remote =
        rava_runtime::adapters::RemoteSet::start(runner, set.as_str(), true).map_err(Failure)?;
    rava_runtime::adapters::register(Box::leak(Box::new(remote)))
        .map_err(|e| Failure(e.to_string()))?;
    let cc = trust
        .host_tools()?
        .tools
        .iter()
        .find(|tool| tool.key == "cc")
        .ok_or_else(|| Failure("the host provides no cc".into()))?
        .inventory
        .clone();
    let tools =
        rava_host::native_build::tools::verify(trust, &BTreeMap::from([("cc".into(), cc)]))?;
    let toolchain = rava_codegen::Toolchain {
        clang: tools.executables["cc"].clone().into_os_string(),
        runtime: archive.to_path_buf(),
    };
    std::fs::create_dir_all(scratch).map_err(|e| Failure(e.to_string()))?;
    let mut rows = Vec::new();
    for (index, test) in export.tests().iter().enumerate() {
        let name = testing_worker::selected_name(&test.key);
        let program = package
            .compile_entry(&test.key)
            .map_err(first)
            .and_then(|program| bind_adapters(package, program, set, true));
        let (reference, native) = match program {
            Err(error) => (format!("not compiled: {error}"), String::new()),
            Ok(program) => {
                let reference =
                    match rava_reference::execute(&program, rava_reference::Config::default()) {
                        Ok(execution) => execution.output,
                        Err(error) => format!("failed: {}", error.diagnostic(&program).message),
                    };
                let executable = scratch.join(format!("test-{index}"));
                let _ = std::fs::remove_file(&executable);
                let native = match rava_codegen::build(&program, &executable, &toolchain) {
                    Err(error) => format!("not built: {error:?}"),
                    Ok(()) => match std::process::Command::new(&executable).env_clear().output() {
                        Ok(output) if output.status.success() => {
                            String::from_utf8_lossy(&output.stdout).into_owned()
                        }
                        Ok(output) => format!(
                            "failed ({}): {}",
                            output.status,
                            String::from_utf8_lossy(&output.stderr)
                        ),
                        Err(error) => format!("not run: {error}"),
                    },
                };
                // Each executable links the whole composed archive; keep none.
                let _ = std::fs::remove_file(&executable);
                (reference, native)
            }
        };
        rows.push(ConformanceResult {
            test: bounded_output(&name),
            reference: bounded_output(&reference),
            native: bounded_output(&native),
        });
    }
    Ok(rows)
}

/// Each declaration's Admission under the current policy (Design 111,
/// implementation notes): exactly one selected record with the derived
/// descriptor and the configuration's target, admitted, fresh, and binding
/// the owner, closure, toolchain, engines and prerequisites.
fn select_admissions(
    view: Adapters<'_>,
    at: Timestamp,
) -> Result<Vec<(Admission, Digest)>, Failure> {
    let trust = view.trust;
    let configuration = view
        .package
        .configuration()
        .ok_or_else(|| Failure("the package has no configuration".into()))?;
    let target = &configuration.record().target;
    let records = selected_records(trust)?;
    let mut result = Vec::with_capacity(view.declarations.len());
    for declaration in view.declarations {
        let descriptor = &derivation(view, declaration)?.digest;
        let refuse = |detail: String| {
            Failure(format!(
                "native_not_authorized: adapter {}: {detail}",
                declaration.path
            ))
        };
        let (admission, digest) = choose(&records, descriptor, target).map_err(refuse)?;
        let expected = Expected {
            authority: &trust.policy.authority,
            owner: &declaration.owner,
            closure: &declaration.closure,
            toolchain: configuration.digest(),
            prerequisites: &declaration.prerequisites,
        };
        if let Some(detail) = refusal(admission, digest, &expected, at) {
            return Err(refuse(detail));
        }
        if declaration
            .recipes
            .iter()
            .any(|recipe| &recipe.recipe.target == target)
        {
            return Err(refuse(
                "compositions do not link recipe outputs in this cut; only qualification builds them".into(),
            ));
        }
        result.push((admission.clone(), digest.clone()));
    }
    Ok(result)
}

/// The one selected admission for a descriptor and target (Design 61 N03).
fn choose<'r>(
    records: &'r [(Admission, Digest)],
    descriptor: &Digest,
    target: &str,
) -> Result<&'r (Admission, Digest), String> {
    let mut candidates = records
        .iter()
        .filter(|(record, _)| &record.descriptor_digest == descriptor && record.target == target);
    match (candidates.next(), candidates.next()) {
        (None, _) => {
            Err("the host policy selects no admission for this descriptor and target".into())
        }
        (Some(one), None) => Ok(one),
        (Some(_), Some(_)) => Err(
            "the host policy selects contradictory admissions for this descriptor and target"
                .into(),
        ),
    }
}

/// What the current package and host require of a selected admission.
struct Expected<'a> {
    authority: &'a str,
    owner: &'a rava_source::package_identity::ModuleId,
    closure: &'a Digest,
    toolchain: &'a Digest,
    prerequisites: &'a Digest,
}

/// Why a selected admission cannot serve a new build at `at`, if it cannot:
/// its state, its review window, or anything it names that changed.
fn refusal(
    admission: &Admission,
    digest: &Digest,
    expected: &Expected<'_>,
    at: Timestamp,
) -> Option<String> {
    let state = match admission.state {
        AdmissionState::Admitted => None,
        AdmissionState::Proposed => Some("proposed"),
        AdmissionState::Suspended => Some("suspended"),
        AdmissionState::Retired => Some("retired"),
    };
    Some(if let Some(state) = state {
        format!("its admission {} is {state}", digest.as_str())
    } else if at < admission.reviewed_at {
        "its admission was reviewed in the future".into()
    } else if at >= admission.next_review {
        format!(
            "its admission was due for review at {}",
            admission.next_review
        )
    } else if admission.authority != expected.authority {
        "its admission names another authority".into()
    } else if &admission.owner != expected.owner {
        "its admission names another owner module".into()
    } else if &admission.native_closure_digest != expected.closure {
        "its native inputs changed since admission".into()
    } else if &admission.toolchain_digest != expected.toolchain {
        "its admission names another toolchain configuration".into()
    } else if &admission.prerequisites_digest != expected.prerequisites {
        "its prerequisites changed since admission".into()
    } else {
        return None;
    })
}

/// The admissions the policy selects, each read from `admissions/` and
/// checked against its name. Rows naming another authority are not trusted.
fn selected_records(trust: &TrustRoot) -> Result<Vec<(Admission, Digest)>, Failure> {
    let mut records = Vec::new();
    for row in &trust.policy.trusted_admissions {
        if row.authority != trust.policy.authority {
            continue;
        }
        let bytes = trust.addressed("admissions", &row.digest, MAX_TRUST_RECORD_BYTES)?;
        let (admission, digest) = Admission::read(&bytes)?;
        if admission.authority != row.authority {
            return Err(Failure(format!(
                "integrity: admission {} names another authority than its policy row",
                digest.as_str()
            )));
        }
        records.push((admission, digest));
    }
    Ok(records)
}

fn admit_command(
    options: &Options,
    standard: &rava_compiler::standard::StandardContext,
) -> Result<Report, Failure> {
    let maintainer = options
        .maintainer
        .clone()
        .ok_or_else(|| missing("--maintainer"))?;
    let reviewer = options
        .reviewer
        .clone()
        .ok_or_else(|| missing("--reviewer"))?;
    let state = options.state.unwrap_or(AdmissionState::Admitted);
    let prepared = prepare(options, standard)?;
    let trust = &prepared.trust;
    let authority = trust.policy.authority.clone();
    let configuration = prepared
        .package
        .configuration()
        .ok_or_else(|| Failure("the package has no configuration".into()))?;
    let target = configuration.record().target.clone();
    let at = now();
    let mut covered = Vec::with_capacity(prepared.declarations.len());
    for declaration in &prepared.declarations {
        covered.push(EvidenceAdapter {
            owner: declaration.owner.clone(),
            descriptor: derivation(prepared.adapters(), declaration)?.digest.clone(),
            native_closure: declaration.closure.clone(),
            prerequisites: declaration.prerequisites.clone(),
        });
    }
    covered.sort();
    // An admitted record cites the latest passing campaign of exactly these
    // adapters, toolchain and target.
    let evidence = match (state, &options.evidence) {
        (AdmissionState::Admitted, None) => return Err(missing("--evidence")),
        (_, None) => None,
        (_, Some(directory)) => {
            let mut found: Option<(QualificationEvidence, Digest)> = None;
            for (name, bytes) in evidence_records(directory)? {
                let (record, digest) = QualificationEvidence::read(&bytes)?;
                if name != format!("{}.json", digest.as_str()) {
                    return Err(Failure(format!(
                        "integrity: evidence/{name} is not named by its digest"
                    )));
                }
                if record.passed
                    && record.adapters == covered
                    && record.target == target
                    && &record.toolchain_digest == configuration.digest()
                    && found
                        .as_ref()
                        .is_none_or(|(best, _)| record.recorded_at > best.recorded_at)
                {
                    found = Some((record, digest));
                }
            }
            match (state, found) {
                (AdmissionState::Admitted, None) => {
                    return Err(Failure(
                        "native_not_authorized: no passing qualification evidence covers these adapters as built now".into(),
                    ));
                }
                (_, found) => found,
            }
        }
    };
    if let Some((record, _)) = &evidence {
        // Each campaign the evidence names is in this trust root and covers
        // one of its adapters.
        for qualification in &record.qualifications {
            let bytes = trust.addressed("qualifications", qualification, MAX_TRUST_RECORD_BYTES)?;
            let (campaign, _) = QualificationCampaign::read(&bytes)?;
            if !record
                .adapters
                .iter()
                .any(|adapter| adapter.descriptor == campaign.descriptor_digest)
            {
                return Err(Failure(
                    "integrity: the evidence names a qualification of another adapter".into(),
                ));
            }
        }
    }
    let mut revision = format!("admitted-{}", at.seconds());
    let mut suffix = 1;
    while revision == trust.policy.revision {
        suffix += 1;
        revision = format!("admitted-{}-{suffix}", at.seconds());
    }
    let mut admitted = Vec::with_capacity(prepared.declarations.len());
    let mut rows = Vec::new();
    let mut human = String::new();
    for adapter in &covered {
        let admission = Admission {
            schema: ADMISSION_SCHEMA.into(),
            version: 1,
            authority: authority.clone(),
            policy_revision: revision.clone(),
            descriptor_digest: adapter.descriptor.clone(),
            owner: adapter.owner.clone(),
            native_closure_digest: adapter.native_closure.clone(),
            toolchain_digest: configuration.digest().clone(),
            target: target.clone(),
            engines: vec!["native".into(), "reference".into()],
            prerequisites_digest: adapter.prerequisites.clone(),
            evidence: evidence.iter().map(|(_, digest)| digest.clone()).collect(),
            maintainer: maintainer.clone(),
            reviewer: reviewer.clone(),
            reviewed_at: at,
            next_review: Timestamp::from_seconds(at.seconds() + 90 * 86_400),
            state,
        };
        admission.check()?;
        let (bytes, digest) = encode_with_digest(&admission, MAX_TRUST_RECORD_BYTES)?;
        let name = format!("{}.json", digest.as_str());
        if trust
            .read_optional(&format!("admissions/{name}"), MAX_TRUST_RECORD_BYTES)?
            .is_none()
        {
            trust.create("admissions", &name, &bytes)?;
        }
        human.push_str(&format!(
            "{} {} as admission {} (next review {})\n",
            match state {
                AdmissionState::Admitted => "admitted",
                AdmissionState::Suspended => "suspended",
                AdmissionState::Retired => "retired",
                AdmissionState::Proposed => "proposed",
            },
            adapter.descriptor.as_str(),
            digest.as_str(),
            admission.next_review
        ));
        rows.push(
            json!({"descriptor": adapter.descriptor.as_str(), "admission": digest.as_str(),
                         "next_review": admission.next_review.to_string()}),
        );
        admitted.push((admission, digest));
    }
    // The new policy revision selects the new records in place of any with
    // the same descriptor and target, so selected records never contradict.
    let previous = selected_records(trust)?;
    let mut selection: Vec<TrustedAdmission> = trust
        .policy
        .trusted_admissions
        .iter()
        .filter(|row| {
            !previous.iter().any(|(record, digest)| {
                digest == &row.digest
                    && admitted.iter().any(|(new, _)| {
                        new.descriptor_digest == record.descriptor_digest
                            && new.target == record.target
                    })
            })
        })
        .cloned()
        .collect();
    selection.extend(admitted.iter().map(|(_, digest)| TrustedAdmission {
        authority: authority.clone(),
        digest: digest.clone(),
    }));
    selection.sort_by(|a, b| a.digest.cmp(&b.digest));
    selection.dedup_by(|a, b| a.digest == b.digest);
    let policy = Policy {
        revision: revision.clone(),
        trusted_admissions: selection,
        ..trust.policy.clone()
    };
    let (policy_bytes, policy_digest) = encode_with_digest(&policy, MAX_TRUST_RECORD_BYTES)?;
    Policy::read(&policy_bytes)?;
    trust.replace("", "policy.json", &policy_bytes)?;
    human.push_str(&format!(
        "policy revision {revision} ({}) selects them\n",
        policy_digest.as_str()
    ));
    Ok((
        json!({"success": true, "admissions": rows, "policy_revision": revision,
               "policy": policy_digest.as_str(),
               "evidence": evidence.as_ref().map(|(_, digest)| digest.as_str())}),
        human,
    ))
}

/// Every `*.json` record in `<output root>/evidence/`, opened without
/// following links below the canonical output root.
fn evidence_records(output_root: &Path) -> Result<Vec<(String, Vec<u8>)>, Failure> {
    use rava_host::source_files::native::Directory;
    use std::io::Read;
    let root = std::fs::canonicalize(output_root)
        .map_err(|e| Failure(format!("cannot open the evidence root: {e}")))?;
    let directory = Directory::open_absolute(&root)
        .and_then(|root| root.open_relative(Path::new("evidence")))
        .map_err(|e| Failure(format!("cannot open the evidence directory: {e}")))?;
    let mut names = Vec::new();
    directory
        .visit_names(MAX_TRUST_RECORDS, |entry| {
            names.push(entry.to_os_string());
            Ok(())
        })
        .map_err(|e| Failure(format!("cannot list the evidence directory: {e}")))?;
    names.sort();
    let mut records = Vec::with_capacity(names.len());
    for entry in names {
        let Some(name) = entry.to_str().filter(|name| name.ends_with(".json")) else {
            continue;
        };
        let file = directory
            .open_regular(Path::new(name))
            .map_err(|e| Failure(format!("cannot open evidence/{name}: {e}")))?;
        let mut bytes = Vec::new();
        file.take(MAX_QUALIFICATION_EVIDENCE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| Failure(format!("cannot read evidence/{name}: {e}")))?;
        if bytes.len() > MAX_QUALIFICATION_EVIDENCE_BYTES {
            return Err(Failure(format!("evidence/{name} is too large")));
        }
        records.push((name.to_string(), bytes));
    }
    Ok(records)
}

fn qualify_command(
    options: &Options,
    standard: &rava_compiler::standard::StandardContext,
) -> Result<Report, Failure> {
    let output_root = OutputRoot::open(
        options
            .output_root
            .as_ref()
            .ok_or_else(|| missing("--output-root"))?,
    )?;
    let prepared = prepare(options, standard)?;
    let trust = &prepared.trust;
    let configuration = prepared
        .package
        .configuration()
        .ok_or_else(|| Failure("no configuration".into()))?;
    let target = configuration.record().target.clone();
    let release =
        configuration.record().profile == rava_source::configuration::BuildProfile::Release;
    let at = now();
    let planned = plans(&prepared)?;
    // Each adapter's campaign, recorded create-only in the trust root.
    let mut bases = Vec::with_capacity(prepared.declarations.len());
    for declaration in &prepared.declarations {
        let campaign = campaign_record(&prepared, declaration)?;
        let (bytes, basis) = encode_with_digest(&campaign, MAX_TRUST_RECORD_BYTES)?;
        let name = format!("{}.json", basis.as_str());
        if trust
            .read_optional(&format!("qualifications/{name}"), MAX_TRUST_RECORD_BYTES)?
            .is_none()
        {
            trust.create("qualifications", &name, &bytes)?;
        }
        bases.push(basis);
    }
    // The qualification composition: both engines from one build. Its plan
    // joins the qualification inputs, one entry per declaration (Design 111,
    // implementation notes).
    let adapters = composition_adapters(prepared.adapters(), &bases)?;
    let (set, composition, _) = adapter_composition(
        prepared.adapters(),
        &adapters,
        true,
        &output_root.path,
        &at.seconds().to_string(),
    )?;
    let mut native = Vec::with_capacity(prepared.declarations.len());
    let mut covered = Vec::with_capacity(prepared.declarations.len());
    for declaration in &prepared.declarations {
        let descriptor = derivation(prepared.adapters(), declaration)?.digest.clone();
        native.push(QualificationNative {
            owner: declaration.owner.clone(),
            descriptor: descriptor.clone(),
            recipe: build_plans(declaration)?,
            executable_plan: composition.plan_digest.clone(),
            closure: declaration.closure.clone(),
            prerequisites: declaration.prerequisites.clone(),
        });
        covered.push(EvidenceAdapter {
            owner: declaration.owner.clone(),
            descriptor,
            native_closure: declaration.closure.clone(),
            prerequisites: declaration.prerequisites.clone(),
        });
    }
    native.sort();
    covered.sort();
    let lock: serde_json::Value = serde_json::from_slice(&prepared.lock)
        .map_err(|_| Failure("the in-memory lock is not JSON".into()))?;
    let field = |name: &str| {
        lock.get(name)
            .cloned()
            .ok_or_else(|| Failure(format!("the lock has no {name}")))
    };
    let inputs = QualificationInputs {
        schema: QUALIFICATION_INPUTS_SCHEMA.into(),
        version: 1,
        configuration: field("configuration")?,
        configuration_digest: Digest::parse(field("configuration_digest")?.as_str().unwrap_or(""))
            .map_err(|_| Failure("the lock's configuration digest is invalid".into()))?,
        graph: field("graph")?,
        sources: field("sources")?,
        selected_modules: field("selected_modules")?,
        standard: field("standard")?,
        observations: field("observations")?,
        interface_evidence: field("interface_evidence")?,
        native,
    };
    let (bytes, inputs_digest) = inputs.encode()?;
    let directory = output_root.path.join("qualification-inputs");
    std::fs::create_dir_all(&directory).map_err(|e| Failure(e.to_string()))?;
    let record = directory.join(format!("{}.json", inputs_digest.as_str()));
    if !record.exists() {
        std::fs::write(&record, &bytes).map_err(|e| Failure(e.to_string()))?;
    }
    let signals = rava_host::test_process::SignalCancellation::install()
        .map_err(|e| Failure(e.to_string()))?;
    let mut rows = Vec::new();
    let mut builds = Vec::new();
    let mut human = format!("qualification inputs {}\n", inputs_digest.as_str());
    let build_inputs = BuildInputs {
        kind: BuildInputsKind::Qualification,
        digest: inputs_digest.clone(),
    };
    for (declaration, recipe, plan, plan_digest) in &planned {
        let prerequisites: BTreeSet<String> = declaration
            .declaration
            .prerequisites
            .iter()
            .map(|p| p.linkage_name.clone())
            .collect();
        let result = run_build(&BuildRequest {
            trust,
            plan,
            plan_digest,
            mode: Mode::Qualification,
            output_root: &output_root,
            sources: &InputSources {
                own: declaration.root.clone(),
                dependencies: declaration.dependency_roots.clone(),
                trees: BTreeMap::new(),
            },
            target: &target,
            release,
            outputs: &recipe.recipe.outputs,
            prerequisites: &prerequisites,
            inputs: build_inputs.clone(),
            now: at,
            cancel: signals.cancellation(),
        })?;
        human.push_str(&format!(
            "built {} → {} (record {})\n",
            recipe.path,
            result.run_directory.display(),
            result.record_digest.as_str()
        ));
        builds.push(result.record_digest.clone());
        rows.push(
            json!({"recipe": recipe.path, "plan_digest": plan_digest.as_str(),
            "run_directory": result.run_directory, "build_record": result.record_digest.as_str(),
            "outputs": result.record.outputs}),
        );
    }
    let composed = run_build(&BuildRequest {
        trust,
        plan: &composition.plan,
        plan_digest: &composition.plan_digest,
        mode: Mode::Qualification,
        output_root: &output_root,
        sources: &composition.sources,
        target: &target,
        release,
        outputs: &composition.outputs,
        prerequisites: &BTreeSet::new(),
        inputs: build_inputs,
        now: at,
        cancel: signals.cancellation(),
    })?;
    drop(signals);
    let archive = composed
        .run_directory
        .join("outputs")
        .join(&composition.archive);
    let runner = composed
        .run_directory
        .join("outputs")
        .join(&composition.runner);
    refuse_initializers(&archive)?;
    human.push_str(&format!(
        "composed adapter set {} → {} (record {})\n",
        set.as_str(),
        composed.run_directory.display(),
        composed.record_digest.as_str()
    ));
    let tests = conformance(
        &prepared.package,
        trust,
        &set,
        &archive,
        &runner,
        &output_root
            .path
            .join("conformance")
            .join(composed.record_digest.as_str()),
    )?;
    for test in &tests {
        human.push_str(&format!(
            "{} {}\n",
            if test.passed() { "passed" } else { "FAILED" },
            test.test
        ));
    }
    // The review evidence: written whether or not the suite passed.
    builds.push(composed.record_digest.clone());
    builds.sort();
    builds.dedup();
    let mut qualifications = bases.clone();
    qualifications.sort();
    qualifications.dedup();
    let passed = !tests.is_empty() && tests.iter().all(ConformanceResult::passed);
    let evidence = QualificationEvidence {
        schema: QUALIFICATION_EVIDENCE_SCHEMA.into(),
        version: 1,
        adapter_set: set.clone(),
        qualification_inputs: inputs_digest.clone(),
        qualifications,
        adapters: covered,
        builds,
        conformance: tests,
        passed,
        target: target.clone(),
        toolchain_digest: configuration.digest().clone(),
        engines: vec!["native".into(), "reference".into()],
        recorded_at: now(),
    };
    let (bytes, evidence_digest) = evidence.encode()?;
    let directory = output_root.path.join("evidence");
    std::fs::create_dir_all(&directory).map_err(|e| Failure(e.to_string()))?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(directory.join(format!("{}.json", evidence_digest.as_str())))
        .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes))
        .map_err(|e| Failure(format!("cannot write the qualification evidence: {e}")))?;
    human.push_str(&format!("evidence {}\n", evidence_digest.as_str()));
    let conformance: Vec<serde_json::Value> = evidence
        .conformance
        .iter()
        .map(|test| json!({"test": test.test, "reference": test.reference, "native": test.native, "passed": test.passed()}))
        .collect();
    Ok((
        json!({"success": passed, "qualification_inputs": inputs_digest.as_str(), "builds": rows,
               "composition": {"adapter_set": set.as_str(), "plan_digest": composition.plan_digest.as_str(),
                               "run_directory": composed.run_directory, "build_record": composed.record_digest.as_str(),
                               "archive": archive, "runner": runner, "staging_bytes": composed.staging_bytes},
               "conformance": conformance, "evidence": evidence_digest.as_str()}),
        human,
    ))
}

// Ordinary commands with admitted adapters (Design 111, implementation notes).

/// The host side of a native graph in `lock`, `check`, `build`, `run` and
/// `reference`: the trust root `--native-policy` names and its composition
/// tools.
pub(crate) struct NativeHost {
    trust: TrustRoot,
    composition: NativeComposition,
}

impl NativeHost {
    pub(crate) fn open(policy: &Path) -> Result<Self, String> {
        let trust = TrustRoot::open(policy).map_err(|e| Failure::from(e).0)?;
        let composition = composition(&trust).map_err(|e| e.0)?;
        Ok(Self { trust, composition })
    }
    pub(crate) fn composition(&self) -> &NativeComposition {
        &self.composition
    }
}

/// A native failure as a package diagnostic, keeping its Design 65 reason.
fn failure_diagnostic(failure: Failure) -> rava_source::Diagnostic {
    let reason = [
        NativeReason::NotAuthorized,
        NativeReason::Integrity,
        NativeReason::InputsMissing,
        NativeReason::BuildLimit,
        NativeReason::BuildFailed,
        NativeReason::PublicationFailed,
        NativeReason::UnsupportedContext,
        NativeReason::UnsupportedSchema,
    ]
    .into_iter()
    .find(|reason| failure.0.starts_with(&format!("{}:", reason.as_str())))
    .unwrap_or(NativeReason::InvalidConfiguration);
    let detail = failure
        .0
        .strip_prefix(&format!("{}: ", reason.as_str()))
        .unwrap_or(&failure.0)
        .to_string();
    package_native::native_error(detail, reason)
}

/// The admissions the current policy selects for `package` and the admitted
/// composition they make, generated under `directory_root`.
struct AdmittedSet {
    rows: LockedNative,
    set: Digest,
    composition: rava_host::native_build::composition::PreparedComposition,
    directory: PathBuf,
}

fn admitted_set(
    host: &NativeHost,
    package: &Package,
    directory_root: &Path,
    name: &str,
) -> Result<AdmittedSet, Failure> {
    let declarations =
        package_native::declarations(package).map_err(|d| Failure(d.message.to_string()))?;
    let derivations = package.adapter_derivations().map_err(|diagnostics| {
        Failure(
            diagnostics
                .first()
                .map_or("the native declarations do not derive".into(), |d| {
                    d.message.to_string()
                }),
        )
    })?;
    let view = Adapters {
        trust: &host.trust,
        package,
        declarations: &declarations,
        derivations: &derivations,
    };
    let at = now();
    let admissions = select_admissions(view, at)?;
    let bases: Vec<Digest> = admissions
        .iter()
        .map(|(_, digest)| digest.clone())
        .collect();
    let adapters = composition_adapters(view, &bases)?;
    let (set, composition, directory) =
        adapter_composition(view, &adapters, false, directory_root, name)?;
    let mut rows = LockedNative::default();
    for (declaration, (admission, digest)) in declarations.iter().zip(&admissions) {
        rows.selections.push(NativeSelection {
            owner: declaration.owner.clone(),
            descriptor: derivation(view, declaration)?.digest.clone(),
            recipe: package_native::build_plan_digest(declaration)
                .map_err(|d| Failure(d.message.to_string()))?,
            executable_plan: composition.plan_digest.clone(),
            admission: digest.clone(),
            closure: declaration.closure.clone(),
            prerequisites: declaration.prerequisites.clone(),
        });
        if !rows
            .observations
            .iter()
            .any(|observation| &observation.record_digest == digest)
        {
            rows.observations.push(NativeObservation {
                authority: admission.authority.clone(),
                record_digest: digest.clone(),
                observed_at: at,
                next_review: admission.next_review,
            });
        }
    }
    rows.sort();
    Ok(AdmittedSet {
        rows,
        set,
        composition,
        directory,
    })
}

/// `rava lock --native-policy`: the native rows the lock records.
pub(crate) fn locked_rows(
    host: &NativeHost,
    package: &Package,
) -> Result<LockedNative, rava_source::Diagnostic> {
    let scratch = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir())
        .map_err(|e| failure_diagnostic(Failure(format!("cannot create scratch space: {e:?}"))))?;
    let admitted =
        admitted_set(host, package, scratch.path(), "lock").map_err(failure_diagnostic)?;
    rava_host::native_build::remove_tree(&admitted.directory);
    Ok(admitted.rows)
}

/// The admitted composition's products a locked program links and runs.
pub(crate) struct AdmittedProducts {
    pub set: Digest,
    pub archive: rava_host::configuration_inputs::composed_runtime::ComposedRuntime,
    pub runner: rava_host::configuration_inputs::composed_runtime::ComposedRuntime,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CacheEntry {
    schema: String,
    version: u64,
    key: Digest,
    run_directory: String,
    build_record: Digest,
    archive: OutputIdentity,
    runner: OutputIdentity,
}
const COMPOSITION_CACHE_SCHEMA: &str = "rava.native.composition-cache";

/// Check rava.lock's native rows against the current policy, then find the
/// admitted composition in the cache under `output_root`, or build it.
pub(crate) fn admitted_products(
    host: &NativeHost,
    package: &Package,
    output_root: Option<&Path>,
) -> Result<AdmittedProducts, String> {
    admitted_products_inner(host, package, output_root).map_err(|failure| failure.0)
}

fn admitted_products_inner(
    host: &NativeHost,
    package: &Package,
    output_root: Option<&Path>,
) -> Result<AdmittedProducts, Failure> {
    let (lock_digest, locked) = package.locked_native().ok_or_else(|| {
        Failure("native_not_authorized: rava.lock records no admitted native selections; run rava lock --native-policy".into())
    })?;
    let output_root =
        OutputRoot::open(output_root.ok_or_else(|| missing("--native-output-root"))?)?;
    let at = now();
    let admitted = admitted_set(
        host,
        package,
        &output_root.path,
        &format!("use-{}-{}", at.seconds(), std::process::id()),
    )?;
    let directory = admitted.directory.clone();
    let result = (|| {
        compare_locked(&admitted, locked)?;
        let configuration = package
            .configuration()
            .ok_or_else(|| Failure("the package has no configuration".into()))?;
        let key = encode_with_digest(
            &json!({"schema": "rava.native.composition-cache-key", "version": 1, "build_record": 2,
                    "selections": locked.selections, "plan": admitted.composition.plan_digest.as_str(),
                    "mode": "admitted", "engines": ["native", "reference"],
                    "tools": host.trust.host_tools()?.plan_tools()}),
            MAX_TRUST_RECORD_BYTES,
        )?
        .1;
        let cache = output_root.path.join("cache");
        let entry_path = cache.join(format!("{}.json", key.as_str()));
        let entry = if entry_path.exists() {
            let bytes = std::fs::read(&entry_path).map_err(|e| Failure(e.to_string()))?;
            let entry: CacheEntry = serde_json::from_slice(&bytes).map_err(|_| {
                Failure(format!(
                    "integrity: {} is not a cache entry",
                    entry_path.display()
                ))
            })?;
            if entry.schema != COMPOSITION_CACHE_SCHEMA || entry.version != 1 || entry.key != key {
                return Err(Failure(format!(
                    "integrity: {} names another composition",
                    entry_path.display()
                )));
            }
            entry
        } else {
            let signals = rava_host::test_process::SignalCancellation::install()
                .map_err(|e| Failure(e.to_string()))?;
            let built = run_build(&BuildRequest {
                trust: &host.trust,
                plan: &admitted.composition.plan,
                plan_digest: &admitted.composition.plan_digest,
                mode: Mode::Admitted,
                output_root: &output_root,
                sources: &admitted.composition.sources,
                target: &configuration.record().target,
                release: configuration.record().profile
                    == rava_source::configuration::BuildProfile::Release,
                outputs: &admitted.composition.outputs,
                prerequisites: &BTreeSet::new(),
                inputs: BuildInputs {
                    kind: BuildInputsKind::Locked,
                    digest: lock_digest.clone(),
                },
                now: at,
                cancel: signals.cancellation(),
            })?;
            drop(signals);
            refuse_initializers(
                &built
                    .run_directory
                    .join("outputs")
                    .join(&admitted.composition.archive),
            )?;
            let output = |path: &str| {
                built
                    .record
                    .outputs
                    .iter()
                    .find(|output| output.path == path)
                    .cloned()
                    .ok_or_else(|| {
                        Failure(format!("build_failed: the composition published no {path}"))
                    })
            };
            let entry = CacheEntry {
                schema: COMPOSITION_CACHE_SCHEMA.into(),
                version: 1,
                key: key.clone(),
                run_directory: built
                    .run_directory
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or_else(|| Failure("the run directory has no name".into()))?
                    .to_string(),
                build_record: built.record_digest.clone(),
                archive: output(&admitted.composition.archive)?,
                runner: output(&admitted.composition.runner)?,
            };
            let (bytes, _) = encode_with_digest(&entry, MAX_TRUST_RECORD_BYTES)?;
            std::fs::create_dir_all(&cache).map_err(|e| Failure(e.to_string()))?;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&entry_path)
                .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes))
                .map_err(|e| Failure(format!("cannot record the composition in the cache: {e}")))?;
            entry
        };
        // A hit re-verifies the BuildRecord; the products are checked again
        // where they are linked or started.
        if entry.run_directory.contains('/') || entry.run_directory.starts_with('.') {
            return Err(Failure(
                "integrity: the cache entry names an unsafe run directory".into(),
            ));
        }
        let run = output_root.path.join(&entry.run_directory);
        let record_bytes = std::fs::read(run.join("build-record.json")).map_err(|e| {
            Failure(format!(
                "integrity: the cached build record is unreadable: {e}"
            ))
        })?;
        let (record, record_digest) = BuildRecord::read(&record_bytes)?;
        if record_digest != entry.build_record
            || record.mode != Mode::Admitted
            || !record
                .execution_plans
                .contains(&admitted.composition.plan_digest)
            || !record.outputs.contains(&entry.archive)
            || !record.outputs.contains(&entry.runner)
        {
            return Err(Failure(
                "integrity: the cached composition does not match its build record".into(),
            ));
        }
        let product = |identity: &OutputIdentity| {
            rava_host::configuration_inputs::composed_runtime::ComposedRuntime {
                path: run.join("outputs").join(&identity.path),
                length: identity.length,
                digest: identity.digest.clone(),
            }
        };
        let products = AdmittedProducts {
            set: admitted.set.clone(),
            archive: product(&entry.archive),
            runner: product(&entry.runner),
        };
        products
            .archive
            .observe()
            .map_err(|e| Failure(format!("integrity: the composed archive changed: {e}")))?;
        products
            .runner
            .observe()
            .map_err(|e| Failure(format!("integrity: the reference runner changed: {e}")))?;
        Ok(products)
    })();
    rava_host::native_build::remove_tree(&directory);
    result
}

/// The policy still selects what rava.lock records: the same selections and
/// observed admissions (their observation time aside).
fn compare_locked(admitted: &AdmittedSet, locked: &LockedNative) -> Result<(), Failure> {
    let same_observations = admitted.rows.observations.len() == locked.observations.len()
        && admitted
            .rows
            .observations
            .iter()
            .zip(&locked.observations)
            .all(|(now, then)| {
                now.authority == then.authority
                    && now.record_digest == then.record_digest
                    && now.next_review == then.next_review
            });
    if admitted.rows.selections != locked.selections || !same_observations {
        return Err(Failure(
            "native_not_authorized: the host policy now selects other admissions or another composition than rava.lock records; run rava lock --native-policy again".into(),
        ));
    }
    Ok(())
}

/// `rava check --native-policy`: rava.lock's native rows still match the
/// current policy. Nothing is built.
pub(crate) fn check_admitted(host: &NativeHost, package: &Package) -> Result<(), String> {
    let (_, locked) = package.locked_native().ok_or_else(|| {
        "native_not_authorized: rava.lock records no admitted native selections; run rava lock --native-policy".to_string()
    })?;
    let scratch = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir())
        .map_err(|e| format!("cannot create scratch space: {e:?}"))?;
    let admitted = admitted_set(host, package, scratch.path(), "check").map_err(|f| f.0)?;
    rava_host::native_build::remove_tree(&admitted.directory);
    compare_locked(&admitted, locked).map_err(|f| f.0)
}

/// Bind a configured program's adapter calls to the admitted composition.
pub(crate) fn bind_configured<'a>(
    package: &Package,
    program: rava_compiler::package::ConfiguredProgram<'a>,
    set: &Digest,
) -> Result<rava_compiler::package::ConfiguredProgram<'a>, String> {
    let layouts = package
        .adapter_layouts()
        .map_err(|d| d.message.to_string())?;
    let table = program
        .program()
        .adapter_table(set.as_str().to_string(), false, layouts)
        .map_err(|e| e.to_string())?;
    program.with_adapters(table).map_err(|e| e.to_string())
}

/// Start the composition's reference runner, after checking its bytes, as
/// this process's adapter set.
pub(crate) fn register_runner(products: &AdmittedProducts) -> Result<(), String> {
    let observed = products
        .runner
        .observe()
        .map_err(|e| format!("integrity: the reference runner changed: {e}"))?;
    let remote = rava_runtime::adapters::RemoteSet::start(
        &products.runner.path,
        products.set.as_str(),
        false,
    )?;
    observed
        .revalidate()
        .map_err(|e| format!("integrity: the reference runner changed: {e}"))?;
    rava_runtime::adapters::register(Box::leak(Box::new(remote))).map_err(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::package_identity::{ModuleId, ModuleOwner};

    fn digest(text: &str) -> Digest {
        digest_bytes(text.as_bytes())
    }
    fn module(domain: &str) -> ModuleId {
        ModuleId {
            owner: ModuleOwner::Local {
                instance: digest("instance"),
            },
            domain: domain.into(),
        }
    }
    fn admission(state: AdmissionState) -> Admission {
        Admission {
            schema: ADMISSION_SCHEMA.into(),
            version: 1,
            authority: "ravalang".into(),
            policy_revision: "admitted-1".into(),
            descriptor_digest: digest("descriptor"),
            owner: module("Witness"),
            native_closure_digest: digest("closure"),
            toolchain_digest: digest("toolchain"),
            target: "aarch64-apple-darwin".into(),
            engines: vec!["native".into(), "reference".into()],
            prerequisites_digest: digest("prerequisites"),
            evidence: vec![digest("evidence")],
            maintainer: "ravalang".into(),
            reviewer: "ravalang".into(),
            reviewed_at: Timestamp::from_seconds(1_000),
            next_review: Timestamp::from_seconds(1_000 + 90 * 86_400),
            state,
        }
    }

    /// Design 61 N03: each fact a selected admission names is checked again
    /// before a new build, and its state and review window must allow it.
    #[test]
    fn a_selected_admission_refuses_on_any_changed_fact_state_or_review_window() {
        let (owner, closure, toolchain, prerequisites) = (
            module("Witness"),
            digest("closure"),
            digest("toolchain"),
            digest("prerequisites"),
        );
        let expected = Expected {
            authority: "ravalang",
            owner: &owner,
            closure: &closure,
            toolchain: &toolchain,
            prerequisites: &prerequisites,
        };
        let name = digest("admission");
        let admitted = admission(AdmissionState::Admitted);
        let last = Timestamp::from_seconds(1_000 + 90 * 86_400 - 1);
        assert_eq!(refusal(&admitted, &name, &expected, last), None);
        assert_eq!(
            refusal(&admitted, &name, &expected, admitted.reviewed_at),
            None
        );
        for (state, word) in [
            (AdmissionState::Proposed, "proposed"),
            (AdmissionState::Suspended, "suspended"),
            (AdmissionState::Retired, "retired"),
        ] {
            let detail = refusal(&admission(state), &name, &expected, last).unwrap();
            assert!(detail.ends_with(&format!("is {word}")), "{detail}");
        }
        let early = Timestamp::from_seconds(999);
        assert!(
            refusal(&admitted, &name, &expected, early)
                .unwrap()
                .contains("reviewed in the future")
        );
        assert!(
            refusal(&admitted, &name, &expected, admitted.next_review)
                .unwrap()
                .contains("due for review")
        );
        type Change = fn(&mut Admission);
        let changed: [(&str, Change); 5] = [
            ("another authority", |a| a.authority = "someone-else".into()),
            ("another owner module", |a| a.owner = module("Other")),
            ("native inputs changed", |a| {
                a.native_closure_digest = digest("edited")
            }),
            ("another toolchain", |a| {
                a.toolchain_digest = digest("other")
            }),
            ("prerequisites changed", |a| {
                a.prerequisites_digest = digest("other")
            }),
        ];
        for (expected_detail, change) in changed {
            let mut record = admitted.clone();
            change(&mut record);
            let detail = refusal(&record, &name, &expected, last).unwrap();
            assert!(detail.contains(expected_detail), "{detail}");
        }
    }

    #[test]
    fn exactly_one_admission_serves_a_descriptor_and_target() {
        let descriptor = digest("descriptor");
        let one = (admission(AdmissionState::Admitted), digest("one"));
        let mut elsewhere = one.clone();
        elsewhere.0.target = "aarch64-unknown-linux-gnu".into();
        let records = [elsewhere.clone(), one.clone()];
        assert_eq!(
            choose(&records, &descriptor, "aarch64-apple-darwin")
                .unwrap()
                .1,
            one.1
        );
        assert!(
            choose(&[elsewhere], &descriptor, "aarch64-apple-darwin")
                .unwrap_err()
                .contains("selects no admission")
        );
        let mut another = one.clone();
        another.1 = digest("two");
        assert!(
            choose(&[one, another], &descriptor, "aarch64-apple-darwin")
                .unwrap_err()
                .contains("contradictory")
        );
    }
}
