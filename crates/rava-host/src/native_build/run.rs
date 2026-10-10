//! One build of one execution plan. Order: check that the mode matches the
//! inputs, check disk room, verify the tools, stage the inputs, run the steps in dependency order under
//! the recipe's limits, validate and publish the outputs, write the record.
//! A failure after staging discards scratch work and outputs and keeps logs.
pub use super::supervisor::StepReport;
use super::{
    cargo, host_failure, identity, outputs,
    staging::{self, InputSources, Staging},
    supervisor::{self, Remaining, StepCommand},
    tools,
    trust_root::TrustRoot,
};
use rava_source::{native::*, package_identity::Digest};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    path::PathBuf,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

pub struct BuildRequest<'a> {
    pub trust: &'a TrustRoot,
    pub plan: &'a ExecutablePlan,
    pub plan_digest: &'a Digest,
    pub mode: Mode,
    pub output_root: &'a identity::OutputRoot,
    pub sources: &'a InputSources,
    pub target: &'a str,
    pub release: bool,
    /// The recipe's published outputs, relative to the work tree.
    pub outputs: &'a [Output],
    /// Linkage names of the declaration's prerequisites.
    pub prerequisites: &'a BTreeSet<String>,
    pub inputs: BuildInputs,
    pub now: Timestamp,
    pub cancel: &'a AtomicBool,
}

#[derive(Debug)]
pub struct BuildResult {
    pub run_directory: PathBuf,
    pub record: BuildRecord,
    pub record_digest: Digest,
    /// The staging tree's size when the steps finished, which the plan's
    /// `staging_bytes` bounds.
    pub staging_bytes: u64,
    pub steps: Vec<StepReport>,
}

/// Steps in dependency order, ties broken by key.
fn order(plan: &ExecutablePlan) -> Result<Vec<&ExpandedStep>, NativeError> {
    let mut done: BTreeSet<&str> = BTreeSet::new();
    let mut result = Vec::with_capacity(plan.steps.len());
    while result.len() < plan.steps.len() {
        let next = plan
            .steps
            .iter()
            .filter(|step| !done.contains(step.key.as_str()))
            .filter(|step| step.after.iter().all(|key| done.contains(key.as_str())))
            .min_by(|a, b| a.key.cmp(&b.key))
            .ok_or_else(|| host_failure("plan steps wait for each other in a cycle"))?;
        done.insert(&next.key);
        result.push(next);
    }
    Ok(result)
}

/// The tool inventories the plan uses, by kind: each step's tool and `{tool}`
/// arguments, plus the rustc and cc that Cargo and rustc steps start, taken
/// from the host. Together they must reproduce the plan's tool inventory
/// digest; otherwise the host's tools are not the ones the plan was made for.
fn plan_tools(
    plan: &ExecutablePlan,
    host: &HostTools,
) -> Result<BTreeMap<String, Digest>, NativeError> {
    let mut tools: BTreeMap<String, Digest> = BTreeMap::new();
    let named = plan.steps.iter().flat_map(|step| {
        std::iter::once(&step.tool).chain(step.argv.iter().filter_map(|argument| match argument {
            ExpandedArgument::Tool(tool) => Some(tool),
            _ => None,
        }))
    });
    for tool in named {
        if let Some(previous) = tools.insert(tool.key.clone(), tool.digest.clone())
            && previous != tool.digest
        {
            return Err(host_failure(format!(
                "the plan names two inventories for {}",
                tool.key
            )));
        }
    }
    let available = host.plan_tools();
    for step in &plan.steps {
        let implied: &[&str] = match step.tool.key.as_str() {
            "cargo" => &["rustc", "cc", "ar"],
            "rustc" => &["cc"],
            _ => &[],
        };
        for key in implied {
            let digest = available.get(*key).ok_or_else(|| {
                NativeError::new(
                    NativeReason::InputsMissing,
                    format!("the host provides no {key} tool"),
                )
            })?;
            tools
                .entry((*key).to_string())
                .or_insert_with(|| digest.clone());
        }
    }
    if tool_inventory_digest(&tools) != plan.tool_inventory_digest {
        return Err(NativeError::new(
            NativeReason::Integrity,
            "the host's tools differ from the plan's tool inventory; derive the plan again",
        ));
    }
    Ok(tools)
}

pub fn run_build(request: &BuildRequest<'_>) -> Result<BuildResult, NativeError> {
    let trust = request.trust;
    let plan = request.plan;
    // 1. An admitted build serves a validated lock and a qualification build
    // its qualification inputs.
    if !matches!(
        (request.mode, request.inputs.kind),
        (Mode::Admitted, BuildInputsKind::Locked)
            | (Mode::Qualification, BuildInputsKind::Qualification)
    ) {
        return Err(NativeError::new(
            NativeReason::NotAuthorized,
            "an admitted build takes a lock's inputs and a qualification build its qualification inputs",
        ));
    }
    // 2. Disk room: the plan's staging allowance.
    let free = identity::free_bytes(&request.output_root.path)?;
    let needed = plan.limits.staging_bytes;
    if free < needed {
        return Err(NativeError::new(
            NativeReason::BuildLimit,
            format!("the build needs {needed} free bytes for staging; {free} are free"),
        ));
    }
    // 3. Tools match their inventories.
    let tool_set = tools::verify(trust, &plan_tools(plan, trust.host_tools()?)?)?;
    // 4. Private staging.
    let staging = Staging::create(
        &request.output_root.path,
        request.plan_digest,
        request.now.seconds(),
    )?;
    let result = execute(request, &staging, &tool_set);
    match result {
        Ok(result) => Ok(result),
        Err(error) => {
            staging::remove_tree(&staging.work);
            staging::remove_tree(&staging.outputs);
            Err(NativeError::new(
                error.reason,
                format!("{} (logs kept in {})", error.detail, staging.logs.display()),
            ))
        }
    }
}

fn execute(
    request: &BuildRequest<'_>,
    staging: &Staging,
    tool_set: &tools::ToolSet,
) -> Result<BuildResult, NativeError> {
    let plan = request.plan;
    staging.stage_inputs(plan, request.sources)?;
    let shims = staging.shims(tool_set)?;
    let mut remaining = Remaining {
        processes: plan.limits.processes,
        concurrent: plan.limits.concurrent_processes,
        cpu_seconds: plan.limits.cpu_seconds as f64,
        deadline: Instant::now() + Duration::from_secs(plan.limits.elapsed_seconds),
        memory_bytes: plan.limits.memory_bytes,
        staging_bytes: plan.limits.staging_bytes,
        log_bytes: plan.limits.log_bytes,
    };
    let mut reports = Vec::new();
    let mut configured_cargo = false;
    for step in order(plan)? {
        let cwd = staging.root.join(&step.cwd);
        std::fs::create_dir_all(&cwd)
            .map_err(|error| host_failure(format!("cannot create {}: {error}", step.cwd)))?;
        for output in &step.outputs {
            if let Some(parent) = staging.root.join(output).parent() {
                std::fs::create_dir_all(parent).map_err(|error| host_failure(error.to_string()))?;
            }
        }
        let environment = staging.environment(&shims, tool_set, &step.environment);
        let program = shims
            .get(&step.tool.key)
            .cloned()
            .ok_or_else(|| host_failure(format!("no shim for {}", step.tool.key)))?;
        let command = |key: String, arguments: Vec<OsString>| StepCommand {
            stdout: staging.logs.join(format!("{key}.stdout")),
            stderr: staging.logs.join(format!("{key}.stderr")),
            key,
            program: program.clone(),
            arguments,
            cwd: cwd.clone(),
            environment: environment.clone(),
        };
        if let Some(expanded) = &step.cargo {
            let vendor = cargo::check_vendor(&staging.root, expanded)?;
            if !configured_cargo {
                staging.cargo_configuration(&vendor)?;
                configured_cargo = true;
            }
            let metadata = command(
                format!("{}.metadata", step.key),
                cargo::metadata_arguments(&staging.root, expanded, request.target),
            );
            let report = supervisor::run(&metadata, &mut remaining, &staging.root, request.cancel)?;
            require_success(&report, &metadata)?;
            let output =
                std::fs::read(&metadata.stdout).map_err(|error| host_failure(error.to_string()))?;
            cargo::check_closure(&output, &staging.root, expanded)?;
            reports.push(report);
            let build = command(
                step.key.clone(),
                cargo::build_arguments(&staging.root, expanded, request.target, request.release),
            );
            let report = supervisor::run(&build, &mut remaining, &staging.root, request.cancel)?;
            require_success(&report, &build)?;
            let messages =
                std::fs::read(&build.stdout).map_err(|error| host_failure(error.to_string()))?;
            cargo::check_messages(&messages, &staging.root, request.prerequisites)?;
            reports.push(report);
        } else {
            let mut arguments = Vec::with_capacity(step.argv.len());
            for argument in &step.argv {
                arguments.push(match argument {
                    ExpandedArgument::Literal(text) => OsString::from(text),
                    ExpandedArgument::Input(input) => staging.root.join(input.path()).into(),
                    ExpandedArgument::Output(path) => staging.root.join(path).into(),
                    ExpandedArgument::Tool(tool) => shims
                        .get(&tool.key)
                        .cloned()
                        .ok_or_else(|| host_failure(format!("no shim for {}", tool.key)))?
                        .into(),
                    ExpandedArgument::GeneratedBindings(_) => {
                        return Err(NativeError::new(
                            NativeReason::InputsMissing,
                            "generated bindings come from the adapter SDK (WP05d)",
                        ));
                    }
                });
            }
            let run = command(step.key.clone(), arguments);
            let report = supervisor::run(&run, &mut remaining, &staging.root, request.cancel)?;
            require_success(&report, &run)?;
            reports.push(report);
        }
        for output in &step.outputs {
            let path = staging.root.join(output);
            if !std::fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
                return Err(host_failure(format!(
                    "step {} did not write its output {output}",
                    step.key
                )));
            }
        }
    }
    let total = staging::tree_size(&staging.root);
    if total > plan.limits.staging_bytes {
        return Err(NativeError::new(
            NativeReason::BuildLimit,
            format!(
                "staging holds {total} bytes; the limit is {}",
                plan.limits.staging_bytes
            ),
        ));
    }
    let mut published = Vec::with_capacity(request.outputs.len());
    let mut output_bytes = 0u64;
    for output in request.outputs {
        let identity = outputs::publish(&staging.work, &staging.outputs, output)?;
        output_bytes += identity.length;
        published.push(identity);
    }
    if output_bytes > plan.limits.output_bytes {
        return Err(NativeError::new(
            NativeReason::BuildLimit,
            format!(
                "outputs hold {output_bytes} bytes; the limit is {}",
                plan.limits.output_bytes
            ),
        ));
    }
    published.sort();
    let record = BuildRecord {
        schema: BUILD_RECORD_SCHEMA.into(),
        version: 1,
        inputs: request.inputs.clone(),
        execution_plans: vec![request.plan_digest.clone()],
        outputs: published,
        mode: request.mode,
        target: request.target.into(),
        engines: vec!["native".into(), "reference".into()],
        reproducibility: Reproducibility {
            state: ReproducibilityState::Unqualified,
            evidence_digest: None,
        },
    };
    let (bytes, record_digest) = record.encode()?;
    let (plan_bytes, _) = plan.encode()?;
    write_new(&staging.root.join("plan.json"), &plan_bytes)?;
    write_new(&staging.root.join("build-record.json"), &bytes)?;
    staging::remove_tree(&staging.work);
    Ok(BuildResult {
        staging_bytes: total,
        run_directory: staging.root.clone(),
        record,
        record_digest,
        steps: reports,
    })
}

fn require_success(report: &StepReport, command: &StepCommand) -> Result<(), NativeError> {
    if report.succeeded() {
        return Ok(());
    }
    Err(NativeError::new(
        NativeReason::BuildFailed,
        format!(
            "step {} {}; see {}",
            report.key,
            match (report.exit_code, report.signal) {
                (Some(code), _) => format!("exited with status {code}"),
                (None, Some(signal)) => format!("was stopped by signal {signal}"),
                _ => "ended without a status".into(),
            },
            command.stderr.display()
        ),
    ))
}

fn write_new(path: &std::path::Path, bytes: &[u8]) -> Result<(), NativeError> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o444)
        .open(path)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .map_err(|error| {
            NativeError::new(
                NativeReason::PublicationFailed,
                format!("cannot write {}: {error}", path.display()),
            )
        })
}
