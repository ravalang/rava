//! Rava source checking, explanation, and native build/run commands.
#![forbid(unsafe_code)]
use rava_codegen::{TemporaryDirectory, Toolchain};
use rava_diagnostics::{Color, Sources};
use rava_source::{Diagnostic, SourceError, SourceLimit, SourceSnapshot, SourceStore};
use serde_json::json;
mod arguments;
mod documentation;
mod explanation;
mod failures;
mod formatting;
mod init;
pub mod launch_policy;
pub mod native;
mod package;
mod reference;
mod testing;
mod testing_render;
mod testing_worker;
mod tooling;
pub mod tooling_command;
mod usage;
use std::{
    ffi::OsString,
    fs::File,
    io::{self, Write},
    path::PathBuf,
    process::Command as Process,
};
pub use usage::{Problem as UsageProblem, UsageError};

pub const HELP: &str = concat!(
    "Rava — native AOT language toolchain\n\nUsage:\n",
    "  rava init DIRECTORY [--name NAME] [--json]\n",
    "  rava check FILE [--json]\n",
    "  rava build FILE -o EXECUTABLE [--json]\n",
    "  rava run FILE [--json] [-- ARGUMENTS...]\n",
    "  rava explain FILE [--json]\n",
    "  rava explain FILE|--manifest PATH --json --metadata\n",
    "  rava doc FILE|--manifest PATH [--locked] [--json]\n",
    "  rava test FILE|--manifest PATH [--list|--doc|--entry NAME] [--reference] [--json]\n",
    "  rava test --manifest PATH --entry NAME [--grant LABEL=NAME] [--timeout-ms MILLISECONDS]\n",
    "  rava reference FILE [--json]\n",
    "  rava primitives [--json]\n",
    "  rava parse FILE [--json]\n",
    "  rava format FILE [--check|--stdout] [--json]\n",
    "  rava format --stdin-filepath PATH\n",
    "  rava format --manifest PATH [--check] [--json]\n",
    "  rava check --manifest PATH [--locked] [--syntax-only] [--json]\n",
    "  rava run|build|reference --manifest PATH [--entry Domain.main] [--locked]\n",
    "  rava run|reference FILE|--manifest PATH [--grants POLICY] [--read LABEL=PATH] [--write LABEL=PATH]\n",
    "  rava run|reference --manifest PATH --grant LABEL=NAME [--grant LABEL=NAME]\n",
    "  rava inspect --permissions FILE|--manifest PATH|--executable PROGRAM [--json]\n",
    "  rava plan FILE|--manifest PATH|--executable PROGRAM [--grants POLICY] [--read LABEL=PATH] [--write LABEL=PATH] [--json]\n",
    "  rava launch PROGRAM [--grants POLICY] [--read LABEL=PATH] [--write LABEL=PATH] [-- ARGUMENTS...]\n",
    "  rava migrate --manifest PATH --grant LABEL=NAME [--grant LABEL=NAME] [--json]\n",
    "  rava lock --manifest PATH [--json]\n",
    "  rava lock --manifest PATH --toolchain FILE [--configuration NAME] [--migrate] [--json]\n",
    "  rava check|build|run|reference|explain|doc|test|format --manifest PATH --toolchain FILE [--configuration NAME]\n",
    "  rava --help\n  rava --version\n\n",
    "Manifest --toolchain FILE uses an explicit host selection and requires a matching v3 lock.\n",
    "--configuration NAME selects the exact named manifest row. --migrate preserves the existing lock pins when converting to v3.\n",
    "Grants: --grants names a launch policy (schema 2); --read and --write grant one file or folder each. --grant selects a manifest's legacy [grants] tables; one launch uses one form.\n",
    "Application arguments follow -- for run, reference and launch. Formatter publication covers Application sources.\n\n",
    "Profile: native AOT. Exact arithmetic, records, variants, functions, narrative queries, packages and explicit capability grants; files, streams, documents, checked media, provider services and bounded concurrent tasks. Includes formatting, semantic explanation and the Rava language server. Parallel query requests use the sequential reference schedule.\n",
    "Diagnostics: --color=auto|always|never; NO_COLOR disables automatic styling.\n",
    "Set RAVA_CLANG or RAVA_RUNTIME_LIB to select native build tools for ordinary commands.\n",
);
pub const VERSION: &str = concat!(
    "rava ",
    env!("CARGO_PKG_VERSION"),
    " (native AOT; formatter, semantic tooling, services and tasks)\n"
);
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    Tooling(tooling_command::Options),
    Native(native::Options),
    TestWorker,
    ConfiguredTestWorker {
        toolchain: PathBuf,
    },
    WithArguments {
        command: Box<Command>,
        input: Vec<OsString>,
    },
    Init {
        directory: PathBuf,
        name: Option<String>,
        json: bool,
    },
    Styled {
        command: Box<Command>,
        color: Color,
    },
    Catalog {
        json: bool,
    },
    Package {
        action: String,
        manifest: PathBuf,
        entry: Option<String>,
        grants: Vec<String>,
        launch: launch_policy::LaunchOptions,
        locked: bool,
        output: Option<PathBuf>,
        json: bool,
        syntax_only: bool,
        format_check: bool,
        toolchain: Option<PathBuf>,
        configuration: Option<String>,
        migrate: bool,
        /// Design 61's host policy for a graph that declares native code.
        native_policy: Option<PathBuf>,
        /// The admitted composition's output root (Design 111).
        native_output_root: Option<PathBuf>,
    },
    Syntax {
        file: PathBuf,
        json: bool,
    },
    Help,
    Version,
    Check {
        file: PathBuf,
        json: bool,
    },
    Format {
        file: PathBuf,
        check: bool,
        stdout: bool,
        json: bool,
    },
    FormatStdin {
        path: PathBuf,
    },
    Build {
        file: PathBuf,
        output: PathBuf,
        json: bool,
    },
    Run {
        file: PathBuf,
        json: bool,
        launch: launch_policy::LaunchOptions,
    },
    Explain {
        file: PathBuf,
        json: bool,
    },
    Reference {
        file: PathBuf,
        json: bool,
        launch: launch_policy::LaunchOptions,
    },
    /// `rava inspect --permissions`: what the entry needs, without running it.
    Inspect {
        target: launch_policy::Target,
        json: bool,
    },
    /// `rava plan`: what a launch would grant, without running the program.
    Plan {
        target: launch_policy::Target,
        launch: launch_policy::LaunchOptions,
        json: bool,
    },
    /// `rava launch`: plan, then start a built program with the resolved policy.
    Launch {
        program: PathBuf,
        launch: launch_policy::LaunchOptions,
        json: bool,
    },
}
impl Command {
    /// Startup allowance for an explicit configured test launch context.
    /// Its capture must occur before a concurrent environment writer exists.
    pub fn test_launch_allowance(&self) -> Option<usize> {
        use std::mem::size_of;
        match self {
            Self::Tooling(options)
                if options.action == tooling_command::Action::Test
                    && options.toolchain.is_some()
                    && !options.list =>
            {
                Some(
                    rava_host::test_capsule::MAX_RESOLVED_METADATA.saturating_sub(
                        options.metadata_bytes() + size_of::<Self>()
                            - size_of::<tooling_command::Options>(),
                    ),
                )
            }
            Self::Styled { command, .. } => command
                .test_launch_allowance()
                .map(|remaining| remaining.saturating_sub(size_of::<Self>())),
            Self::WithArguments { command, input } => {
                command.test_launch_allowance().map(|remaining| {
                    remaining.saturating_sub(
                        size_of::<Self>()
                            + input.capacity() * size_of::<OsString>()
                            + input.iter().map(OsString::capacity).sum::<usize>(),
                    )
                })
            }
            _ => None,
        }
    }
}
pub fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Command, UsageError> {
    let (args, input) = arguments::split_application_arguments(args.into_iter().collect());
    let mut color = None;
    let mut filtered = Vec::new();
    let mut literal = false;
    for arg in args {
        if arg == "--" {
            literal = true;
        }
        if !literal && let Some(value) = arg.to_str().and_then(|s| s.strip_prefix("--color=")) {
            if color.is_some() {
                return Err(
                    UsageError::duplicate("--color").with_color(color.unwrap_or(Color::Auto))
                );
            }
            color = Some(
                Color::parse(value)
                    .ok_or_else(|| UsageError::choice("--color", &["auto", "always", "never"]))?,
            );
        } else {
            filtered.push(arg);
        }
    }
    let command =
        parse_args_plain(filtered).map_err(|e| e.with_color(color.unwrap_or(Color::Auto)))?;
    let command = match color {
        Some(color) => Command::Styled {
            command: Box::new(command),
            color,
        },
        None => command,
    };
    Ok(if input.is_empty() {
        command
    } else {
        Command::WithArguments {
            command: Box::new(command),
            input,
        }
    })
}
fn parse_init(args: &[OsString]) -> Result<Command, UsageError> {
    let mut directory = None;
    let mut name = None;
    let mut json = false;
    let mut literal = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if !literal && arg == "--" {
            literal = true;
            continue;
        }
        if !literal && arg == "--name" {
            if name.is_some() {
                return Err(UsageError::duplicate("--name"));
            }
            name = Some(
                args.next()
                    .and_then(|s| s.to_str())
                    .ok_or_else(|| UsageError::missing("--name", "a UTF-8 project name"))?
                    .to_owned(),
            );
        } else if !literal && arg == "--json" {
            if json {
                return Err(UsageError::duplicate("--json"));
            }
            json = true;
        } else if !literal && arg.as_encoded_bytes().starts_with(b"-") {
            return Err(UsageProblem::UnknownOption {
                command: "init".into(),
                option: arg.to_string_lossy().into_owned(),
            }
            .into());
        } else if directory.replace(PathBuf::from(arg)).is_some() {
            return Err(UsageProblem::SourceCount.into());
        }
    }
    Ok(Command::Init {
        directory: directory.ok_or_else(|| UsageError::missing("init", "DIRECTORY"))?,
        name,
        json,
    })
}
/// `rava inspect --permissions TARGET [--json]`, `rava plan TARGET [GRANTS] [--json]` and
/// `rava launch PROGRAM [GRANTS] [-- ARGUMENTS...]`, where TARGET is a source file,
/// `--manifest PATH` or `--executable PROGRAM`.
fn parse_permissions(name: &str, args: &[OsString]) -> Result<Command, UsageError> {
    let mut permissions = false;
    let mut json = false;
    let mut manifest = None;
    let mut executable = None;
    let mut file = None;
    let mut launch = launch_policy::LaunchOptions::default();
    let mut i = 0;
    let value = |i: usize, option: &str, what: &str| {
        args.get(i)
            .cloned()
            .ok_or_else(|| UsageError::missing(option, what))
    };
    while i < args.len() {
        let arg = &args[i];
        if arg == "--permissions" && name == "inspect" {
            if permissions {
                return Err(UsageError::duplicate("--permissions"));
            }
            permissions = true;
        } else if arg == "--json" {
            if json {
                return Err(UsageError::duplicate("--json"));
            }
            json = true;
        } else if arg == "--manifest" && name != "launch" {
            if manifest.is_some() {
                return Err(UsageError::duplicate("--manifest"));
            }
            i += 1;
            manifest = Some(PathBuf::from(value(i, "--manifest", "a path")?));
        } else if arg == "--executable" && name != "launch" {
            if executable.is_some() {
                return Err(UsageError::duplicate("--executable"));
            }
            i += 1;
            executable = Some(PathBuf::from(value(i, "--executable", "a program")?));
        } else if arg == "--grants" && name != "inspect" {
            if launch.grants.is_some() {
                return Err(UsageError::duplicate("--grants"));
            }
            i += 1;
            launch.grants = Some(PathBuf::from(value(i, "--grants", "a launch policy file")?));
        } else if (arg == "--read" || arg == "--write" || arg == "--site" || arg == "--listen")
            && name != "inspect"
        {
            let (option, kind, form) = match arg.to_str().unwrap_or_default() {
                "--read" => ("--read", rava_host::policy::FlagKind::Read, "LABEL=PATH"),
                "--write" => ("--write", rava_host::policy::FlagKind::Write, "LABEL=PATH"),
                "--listen" => (
                    "--listen",
                    rava_host::policy::FlagKind::Listen,
                    "LABEL=ADDRESS",
                ),
                _ => ("--site", rava_host::policy::FlagKind::Site, "LABEL=ORIGIN"),
            };
            i += 1;
            let flag = value(i, option, form)?;
            launch.flags.push((
                kind,
                flag.to_str()
                    .ok_or_else(|| UsageError::missing(option, &format!("a UTF-8 {form}")))?
                    .to_owned(),
            ));
        } else if arg.to_str().is_some_and(|a| a.starts_with("--")) {
            return Err(UsageError::only(
                &arg.to_string_lossy(),
                &[
                    "inspect",
                    "plan",
                    "launch",
                    "check",
                    "run",
                    "build",
                    "reference",
                ],
            ));
        } else if file.is_none() {
            file = Some(PathBuf::from(arg));
        } else {
            return Err(UsageError::exclusive(&["FILE", "a second FILE"]));
        }
        i += 1;
    }
    if name == "launch" {
        let program = file.ok_or_else(|| UsageError::missing("launch", "a built program"))?;
        return Ok(Command::Launch {
            program,
            launch,
            json,
        });
    }
    if name == "inspect" && !permissions {
        return Err(UsageError::missing("inspect", "--permissions"));
    }
    let target = match (file, manifest, executable) {
        (Some(file), None, None) => launch_policy::Target::File(file),
        (None, Some(manifest), None) => launch_policy::Target::Manifest(manifest),
        (None, None, Some(program)) => launch_policy::Target::Executable(program),
        (None, None, None) => return Err(UsageError::from(UsageProblem::MissingSource)),
        _ => {
            return Err(UsageError::exclusive(&[
                "FILE",
                "--manifest PATH",
                "--executable PROGRAM",
            ]));
        }
    };
    // A package compiles through its manifest, as `rava check` does.
    if let launch_policy::Target::Manifest(manifest) = target {
        return Ok(Command::Package {
            action: name.into(),
            manifest,
            entry: None,
            grants: Vec::new(),
            launch,
            locked: false,
            output: None,
            json,
            syntax_only: false,
            format_check: false,
            toolchain: None,
            configuration: None,
            migrate: false,
            native_policy: None,
            native_output_root: None,
        });
    }
    Ok(if name == "inspect" {
        Command::Inspect { target, json }
    } else {
        Command::Plan {
            target,
            launch,
            json,
        }
    })
}
/// `rava migrate --manifest PATH --grant LABEL=NAME ... [--json]`.
fn parse_migrate(args: &[OsString]) -> Result<Command, UsageError> {
    let mut json = false;
    let mut manifest = None;
    let mut grants = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--json" {
            if json {
                return Err(UsageError::duplicate("--json"));
            }
            json = true;
        } else if arg == "--manifest" {
            if manifest.is_some() {
                return Err(UsageError::duplicate("--manifest"));
            }
            i += 1;
            manifest =
                Some(PathBuf::from(args.get(i).cloned().ok_or_else(|| {
                    UsageError::missing("--manifest", "a path")
                })?));
        } else if arg == "--grant" {
            i += 1;
            let mapping = args
                .get(i)
                .and_then(|a| a.to_str())
                .ok_or_else(|| UsageError::missing("--grant", "LABEL=NAME"))?;
            grants.push(mapping.to_owned());
        } else {
            return Err(UsageError::only(&arg.to_string_lossy(), &["migrate"]));
        }
        i += 1;
    }
    let manifest = manifest.ok_or_else(|| UsageError::missing("migrate", "--manifest PATH"))?;
    Ok(Command::Package {
        action: "migrate".into(),
        manifest,
        entry: None,
        grants,
        launch: launch_policy::LaunchOptions::default(),
        locked: false,
        output: None,
        json,
        syntax_only: false,
        format_check: false,
        toolchain: None,
        configuration: None,
        migrate: false,
        native_policy: None,
        native_output_root: None,
    })
}
fn parse_args_plain(args: impl IntoIterator<Item = OsString>) -> Result<Command, UsageError> {
    let args: Vec<_> = args.into_iter().collect();
    match args.as_slice() {
        [] => return Ok(Command::Help),
        [flag] if flag == "--help" || flag == "-h" => return Ok(Command::Help),
        [flag] if flag == "--version" || flag == "-V" => return Ok(Command::Version),
        _ => {}
    }
    if args.as_slice() == [OsString::from("__rava_test_worker_v1")] {
        return Ok(Command::TestWorker);
    }
    if let [command, option, path] = args.as_slice()
        && command == "__rava_test_worker_v1"
        && option == "--toolchain"
    {
        return Ok(Command::ConfiguredTestWorker {
            toolchain: PathBuf::from(path),
        });
    }
    let metadata = args
        .iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "--metadata");
    if args
        .first()
        .is_some_and(|a| a == "doc" || a == "test" || (a == "explain" && metadata))
    {
        return tooling_command::parse(&args).map(Command::Tooling);
    }
    if args.first().is_some_and(|a| a == "init") {
        return parse_init(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "native") {
        return native::parse(&args).map(Command::Native);
    }
    if args.first().is_some_and(|a| a == "primitives") {
        return match args.as_slice() {
            [_] => Ok(Command::Catalog { json: false }),
            [_, flag] if flag == "--json" => Ok(Command::Catalog { json: true }),
            _ => Err(UsageProblem::CatalogOptions.into()),
        };
    }
    let name = args
        .first()
        .and_then(|a| a.to_str())
        .ok_or_else(|| UsageError::from(UsageProblem::CommandEncoding))?;
    if matches!(name, "inspect" | "plan" | "launch") {
        return parse_permissions(name, &args[1..]);
    }
    if name == "migrate" {
        return parse_migrate(&args[1..]);
    }
    if ![
        "check",
        "build",
        "run",
        "explain",
        "reference",
        "lock",
        "parse",
        "format",
    ]
    .contains(&name)
    {
        return Err(UsageProblem::UnknownCommand(name.into()).into());
    }
    let mut manifest = None;
    let mut entry = None;
    let mut grants = Vec::new();
    let mut launch = launch_policy::LaunchOptions::default();
    let mut locked = false;
    let mut toolchain = None;
    let mut configuration = None;
    let mut migrate = false;
    let mut native_policy = None;
    let mut native_output_root = None;
    let mut syntax_only = name == "parse";
    let mut json = false;
    let mut output = None;
    let mut format_check = false;
    let mut format_stdout = false;
    let mut format_stdin = None;
    let mut file = None;
    let mut literal = false;
    let mut i = 1;
    while i < args.len() {
        let arg = &args[i];
        if !literal && arg == "--" {
            literal = true;
            i += 1;
            continue;
        }
        if !literal && arg == "--manifest" {
            if manifest.is_some() {
                return Err(UsageError::duplicate("--manifest"));
            }
            i += 1;
            manifest =
                Some(PathBuf::from(args.get(i).ok_or_else(|| {
                    UsageError::missing("--manifest", "a path")
                })?));
        } else if !literal && arg == "--toolchain" {
            if toolchain.is_some() {
                return Err(UsageError::duplicate("--toolchain"));
            }
            i += 1;
            toolchain =
                Some(PathBuf::from(args.get(i).ok_or_else(|| {
                    UsageError::missing("--toolchain", "a selection file")
                })?));
        } else if !literal && arg == "--configuration" {
            if configuration.is_some() {
                return Err(UsageError::duplicate("--configuration"));
            }
            i += 1;
            configuration = Some(
                args.get(i)
                    .and_then(|name| name.to_str())
                    .filter(|name| !name.is_empty())
                    .ok_or_else(|| {
                        UsageError::missing("--configuration", "an exact UTF-8 row name")
                    })?
                    .to_owned(),
            );
        } else if !literal && arg == "--native-policy" {
            if !["lock", "check", "build", "run", "reference"].contains(&name) {
                return Err(UsageError::only(
                    "--native-policy",
                    &["lock", "check", "build", "run", "reference"],
                ));
            }
            if native_policy.is_some() {
                return Err(UsageError::duplicate("--native-policy"));
            }
            i += 1;
            native_policy = Some(PathBuf::from(args.get(i).ok_or_else(|| {
                UsageError::missing("--native-policy", "the trust root's policy.json")
            })?));
        } else if !literal && arg == "--native-output-root" {
            if !["build", "run", "reference"].contains(&name) {
                return Err(UsageError::only(
                    "--native-output-root",
                    &["build", "run", "reference"],
                ));
            }
            if native_output_root.is_some() {
                return Err(UsageError::duplicate("--native-output-root"));
            }
            i += 1;
            native_output_root =
                Some(PathBuf::from(args.get(i).ok_or_else(|| {
                    UsageError::missing("--native-output-root", "a directory")
                })?));
        } else if !literal && arg == "--migrate" {
            if name != "lock" {
                return Err(UsageError::only("--migrate", &["lock"]));
            }
            if migrate {
                return Err(UsageError::duplicate("--migrate"));
            }
            migrate = true;
        } else if !literal && arg == "--grants" {
            if !["run", "reference"].contains(&name) {
                return Err(UsageError::only("--grants", &["run", "reference"]));
            }
            if launch.grants.is_some() {
                return Err(UsageError::duplicate("--grants"));
            }
            i += 1;
            launch.grants =
                Some(PathBuf::from(args.get(i).ok_or_else(|| {
                    UsageError::missing("--grants", "a launch policy file")
                })?));
        } else if !literal
            && (arg == "--read" || arg == "--write" || arg == "--site" || arg == "--listen")
        {
            let option = match arg.to_str().unwrap_or_default() {
                "--read" => "--read",
                "--write" => "--write",
                "--listen" => "--listen",
                _ => "--site",
            };
            if !["run", "reference"].contains(&name) {
                return Err(UsageError::only(option, &["run", "reference"]));
            }
            let kind = match option {
                "--read" => rava_host::policy::FlagKind::Read,
                "--write" => rava_host::policy::FlagKind::Write,
                "--listen" => rava_host::policy::FlagKind::Listen,
                _ => rava_host::policy::FlagKind::Site,
            };
            i += 1;
            launch.flags.push((
                kind,
                args.get(i)
                    .and_then(|s| s.to_str())
                    .ok_or_else(|| {
                        UsageError::missing(
                            option,
                            if option == "--site" {
                                "LABEL=ORIGIN"
                            } else if option == "--listen" {
                                "LABEL=ADDRESS"
                            } else {
                                "LABEL=PATH"
                            },
                        )
                    })?
                    .to_owned(),
            ));
        } else if !literal && arg == "--grant" {
            i += 1;
            grants.push(
                args.get(i)
                    .and_then(|s| s.to_str())
                    .ok_or_else(|| UsageError::missing("--grant", "label=name"))?
                    .to_owned(),
            );
        } else if !literal && arg == "--entry" {
            if entry.is_some() {
                return Err(UsageError::duplicate("--entry"));
            }
            i += 1;
            entry = Some(
                args.get(i)
                    .and_then(|s| s.to_str())
                    .ok_or_else(|| UsageError::missing("--entry", "a qualified function name"))?
                    .to_string(),
            );
        } else if !literal && arg == "--locked" {
            if locked {
                return Err(UsageError::duplicate("--locked"));
            }
            locked = true;
        } else if !literal && arg == "--syntax-only" {
            if name != "check" {
                return Err(UsageError::only("--syntax-only", &["check"]));
            }
            if syntax_only {
                return Err(UsageError::duplicate("--syntax-only"));
            }
            syntax_only = true;
        } else if !literal && arg == "--json" {
            if json {
                return Err(UsageError::duplicate("--json"));
            }
            json = true;
        } else if !literal && arg == "--stdin-filepath" {
            if name != "format" {
                return Err(UsageError::only("--stdin-filepath", &["format"]));
            }
            if format_stdin.is_some() {
                return Err(UsageError::duplicate("--stdin-filepath"));
            }
            i += 1;
            format_stdin = Some(PathBuf::from(args.get(i).ok_or_else(|| {
                UsageError::missing("--stdin-filepath", "a logical source path")
            })?));
        } else if !literal && arg == "--check" {
            if name != "format" {
                return Err(UsageError::only("--check", &["format"]));
            }
            if format_check {
                return Err(UsageError::duplicate("--check"));
            }
            if format_stdout {
                return Err(UsageError::exclusive(&["--check", "--stdout"]));
            }
            format_check = true;
        } else if !literal && arg == "--stdout" {
            if name != "format" {
                return Err(UsageError::only("--stdout", &["format"]));
            }
            if format_stdout {
                return Err(UsageError::duplicate("--stdout"));
            }
            if format_check {
                return Err(UsageError::exclusive(&["--check", "--stdout"]));
            }
            format_stdout = true;
        } else if !literal && arg == "-o" {
            if name != "build" {
                return Err(UsageError::only("-o", &["build"]));
            }
            if output.is_some() {
                return Err(UsageError::duplicate("-o"));
            }
            i += 1;
            output =
                Some(PathBuf::from(args.get(i).ok_or_else(|| {
                    UsageError::missing("-o", "an output path")
                })?));
        } else if !literal && arg.to_str().is_some_and(|s| s.starts_with('-')) {
            return Err(UsageProblem::UnknownOption {
                command: name.into(),
                option: arg.to_string_lossy().into_owned(),
            }
            .into());
        } else if file.replace(PathBuf::from(arg)).is_some() {
            return Err(UsageProblem::SourceCount.into());
        }
        i += 1;
    }
    if format_stdin.is_some()
        && (file.is_some()
            || manifest.is_some()
            || format_check
            || format_stdout
            || json
            || toolchain.is_some()
            || configuration.is_some())
    {
        return Err(UsageError::exclusive(&[
            "--stdin-filepath",
            "FILE / --manifest / --check / --stdout / --json",
        ]));
    }
    if let Some(path) = format_stdin {
        if entry.is_some() || !grants.is_empty() || locked || output.is_some() || syntax_only {
            return Err(UsageProblem::FormatStdin.into());
        }
        return Ok(Command::FormatStdin { path });
    }
    if !grants.is_empty() && !launch.is_empty() {
        return Err(UsageError::exclusive(&[
            "--grant",
            "--grants / --read / --write",
        ]));
    }
    if let Some(manifest) = manifest {
        if file.is_some() {
            return Err(UsageError::exclusive(&["FILE", "--manifest PATH"]));
        }
        if name == "build" && output.is_none() {
            return Err(UsageError::missing("build", "-o EXECUTABLE"));
        }
        if name == "format" && format_stdout {
            return Err(UsageError::exclusive(&["--stdout", "--manifest"]));
        }
        if name == "format" && !grants.is_empty() {
            return Err(UsageError::only("--grant", &["run", "reference"]));
        }
        if name == "format" && locked {
            return Err(UsageError::only(
                "--locked",
                &["check", "build", "run", "reference", "explain"],
            ));
        }
        if entry.is_some() && !["run", "build", "reference"].contains(&name) {
            return Err(UsageError::only("--entry", &["run", "build", "reference"]));
        }
        if locked && (name == "lock" || syntax_only) {
            return Err(UsageProblem::LockedSyntax.into());
        }
        if configuration.is_some() && toolchain.is_none() {
            return Err(UsageError::missing("--configuration", "--toolchain FILE"));
        }
        if migrate && toolchain.is_none() {
            return Err(UsageError::missing("--migrate", "--toolchain FILE"));
        }
        if native_policy.is_some() && toolchain.is_none() {
            return Err(UsageError::missing("--native-policy", "--toolchain FILE"));
        }
        if native_output_root.is_some() && native_policy.is_none() {
            return Err(UsageError::missing(
                "--native-output-root",
                "--native-policy FILE",
            ));
        }
        return Ok(Command::Package {
            action: name.into(),
            manifest,
            entry,
            grants,
            launch,
            locked,
            output,
            json,
            syntax_only,
            format_check,
            toolchain,
            configuration,
            migrate,
            native_policy,
            native_output_root,
        });
    }
    if entry.is_some()
        || !grants.is_empty()
        || locked
        || name == "lock"
        || toolchain.is_some()
        || configuration.is_some()
        || native_policy.is_some()
        || native_output_root.is_some()
    {
        return Err(UsageProblem::RequiresManifest.into());
    }
    let file = file.ok_or_else(|| UsageError::from(UsageProblem::MissingSource))?;
    if syntax_only {
        return Ok(Command::Syntax { file, json });
    }
    match name {
        "check" => Ok(Command::Check { file, json }),
        "format" => Ok(Command::Format {
            file,
            check: format_check,
            stdout: format_stdout,
            json,
        }),
        "run" => Ok(Command::Run { file, json, launch }),
        "explain" => Ok(Command::Explain { file, json }),
        "reference" => Ok(Command::Reference { file, json, launch }),
        "build" => Ok(Command::Build {
            file,
            output: output.ok_or_else(|| UsageError::missing("build", "-o EXECUTABLE"))?,
            json,
        }),
        _ => unreachable!(),
    }
}
fn write_stdout(text: &str) -> Result<(), io::Error> {
    rava_source::diagnostic::output::write_all(&mut io::stdout().lock(), text.as_bytes()).map_err(
        |e| {
            report(None, &[e.diagnostic()], REPORT_JSON.get());
            e.error
        },
    )
}
thread_local! { static REPORT_JSON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
struct JsonScope(bool);
impl Drop for JsonScope {
    fn drop(&mut self) {
        REPORT_JSON.set(self.0);
    }
}
thread_local! { static REPORT_COLOR: std::cell::Cell<Color> = const { std::cell::Cell::new(Color::Auto) }; }
struct ColorScope(Color);
impl Drop for ColorScope {
    fn drop(&mut self) {
        REPORT_COLOR.set(self.0);
    }
}
pub fn terminal_text(value: &str) -> String {
    rava_diagnostics::text(value)
}
fn report(source: Option<&SourceSnapshot>, diagnostics: &[Diagnostic], json_output: bool) {
    report_all(&Sources::new(source), diagnostics, json_output);
}
fn report_all(sources: &Sources<'_>, diagnostics: &[Diagnostic], json_output: bool) {
    let mut output = io::stderr().lock();
    if json_output {
        let report = json!({"success":false,"profile":"M06-04-tasks","diagnostics":diagnostics.iter().map(|d|rava_diagnostics::diagnostic_json(sources,d)).collect::<Vec<_>>()});
        let _ = writeln!(output, "{report}");
    } else {
        for (i, diagnostic) in diagnostics.iter().enumerate() {
            if i > 0 {
                let _ = writeln!(output);
            }
            let _ = write!(
                output,
                "{}",
                rava_diagnostics::human(diagnostic, sources, REPORT_COLOR.get().stderr())
            );
        }
    }
}
pub fn report_usage(error: &UsageError, json: bool) {
    let _scope = ColorScope(REPORT_COLOR.replace(error.color));
    report(None, &[error.diagnostic()], json);
}

fn build_error(
    error: rava_codegen::BuildError,
    json: bool,
    program: &rava_core::VerifiedProgram,
) -> u8 {
    report_all(
        &Sources::new(program.sources().iter().map(std::sync::Arc::as_ref)),
        &[error.diagnostic()],
        json,
    );
    2
}

pub fn execute(command: Command) -> u8 {
    execute_with_arguments(command, &[], 0, None)
}
/// Execute with a caller-owned environment and working-directory observation.
pub fn execute_with_launch_context(
    command: Command,
    launch: &rava_host::test_process::launch::LaunchContext,
) -> u8 {
    execute_with_arguments(command, &[], 0, Some(launch))
}
pub fn report_launch_error(error: &rava_host::test_process::launch::LaunchError, json: bool) {
    let diagnostic = match error {
        rava_host::test_process::launch::LaunchError::Limit(limit) => {
            rava_runtime::RuntimeError::budget(
                limit.resource,
                limit.maximum as u64,
                Some(limit.observed as u64),
            )
            .diagnostic("E_LIMIT", "capture test launch context")
        }
        other => rava_runtime::test_worker::fault(format!(
            "The test launch context could not be captured: {other:?}."
        )),
    };
    report(None, &[diagnostic], json);
}
fn execute_with_arguments(
    command: Command,
    input: &[OsString],
    input_metadata: usize,
    launch: Option<&rava_host::test_process::launch::LaunchContext>,
) -> u8 {
    if let Command::WithArguments { command, input } = command {
        let metadata = std::mem::size_of::<Vec<OsString>>()
            + input.capacity() * std::mem::size_of::<OsString>()
            + input.iter().map(OsString::capacity).sum::<usize>();
        return execute_with_arguments(*command, &input, metadata, launch);
    }

    if let Command::Styled { command, color } = command {
        let _scope = ColorScope(REPORT_COLOR.replace(color));
        return execute_with_arguments(*command, input, input_metadata, launch);
    }
    if command == Command::TestWorker {
        return testing_worker::execute();
    }
    if let Command::ConfiguredTestWorker { toolchain } = command {
        return testing_worker::execute_with_configuration_provider(|configuration, remaining| {
            let path_bytes = std::mem::size_of::<PathBuf>() + toolchain.capacity();
            let retained = rava_host::test_capsule::MAX_RESOLVED_METADATA - remaining + path_bytes;
            let session = rava_compiler::package::HostSession::open(&toolchain, retained)
                .map_err(|error| vec![error])?;
            session
                .restore_configuration(
                    &configuration.digest,
                    remaining.saturating_sub(session.metadata_bytes() + path_bytes),
                )
                .map_err(|error| vec![error])
        });
    }
    // A file without a manifest is checked as the language under development.
    let standard_context = rava_compiler::standard::StandardContext::capture()
        .with_profile(rava_core::LanguageProfile::CURRENT);

    let json_output = match &command {
        Command::Tooling(options) => options.json,
        Command::Native(options) => options.json,
        Command::Init { json, .. }
        | Command::Catalog { json }
        | Command::Package { json, .. }
        | Command::Syntax { json, .. }
        | Command::Check { json, .. }
        | Command::Format { json, .. }
        | Command::Build { json, .. }
        | Command::Run { json, .. }
        | Command::Explain { json, .. }
        | Command::Reference { json, .. }
        | Command::Inspect { json, .. }
        | Command::Plan { json, .. }
        | Command::Launch { json, .. } => *json,
        _ => false,
    };
    let _json_scope = JsonScope(REPORT_JSON.replace(json_output));
    let launching = matches!(&command, Command::Run { .. } | Command::Reference { .. })
        || matches!(&command, Command::Package { action, .. } if action == "run" || action == "reference");
    if launching && let Err(error) = rava_runtime::arguments::validate_os_arguments(input) {
        report(None, &[error.diagnostic()], json_output);
        return 1;
    }
    if let Command::Tooling(options) = command {
        return tooling::execute(options, &standard_context, launch);
    }
    if let Command::Native(options) = command {
        return native::execute(options, &standard_context);
    }
    // A built executable is described from its embedded section, never by running it.
    if let Command::Inspect {
        target: launch_policy::Target::Executable(program),
        json,
    } = &command
    {
        return match rava_host::policy::read_description(program) {
            Ok(description) => launch_policy::print_description(&description, *json),
            Err(error) => {
                report(None, &[error.diagnostic("E_GRANT")], *json);
                1
            }
        };
    }
    if let Command::Plan {
        target: launch_policy::Target::Executable(program),
        launch,
        json,
    } = &command
    {
        return match rava_host::policy::read_description(program) {
            Ok(description) => launch_policy::print_plan(&description, launch, *json),
            Err(error) => {
                report(None, &[error.diagnostic("E_GRANT")], *json);
                1
            }
        };
    }
    #[cfg(unix)]
    if let Command::Launch {
        program,
        launch,
        json,
    } = &command
    {
        return launch_policy::launch(program, launch, input, *json);
    }
    if let Command::Init {
        directory,
        name,
        json,
    } = command
    {
        return init::run(
            &directory,
            name.as_deref(),
            json,
            REPORT_COLOR.get(),
            &mut io::stdout().lock(),
            &mut io::stderr().lock(),
        );
    }

    if let Command::Catalog { json } = command {
        let rows = rava_compiler::catalog::PRIMITIVES.iter().map(|p|json!({"name":p.name,"parameters":p.parameters.iter().map(|(label,ty)|json!({"label":label,"type":ty})).collect::<Vec<_>>(),"result":p.result,"signature_details":p.signature_details,"effects":p.effects,"ownership":p.ownership,"authority":p.authority,"constraints":p.constraints,"available":p.available,"diagnostic":p.diagnostic,"milestone":format!("M{:02}",p.milestone)})).collect::<Vec<_>>();
        let text = if json {
            format!("{}\n", json!({"profile":"M06-04-tasks","primitives":rows}))
        } else {
            rava_compiler::catalog::PRIMITIVES
                .iter()
                .map(|p| {
                    format!(
                        "{}: {} — {} (M{:02})\n",
                        p.name,
                        p.result,
                        if p.available {
                            "available"
                        } else {
                            "unavailable"
                        },
                        p.milestone
                    )
                })
                .collect()
        };
        return if write_stdout(&text).is_ok() { 0 } else { 74 };
    }
    if matches!(command, Command::Package { .. }) {
        return package::execute(command, &standard_context, input, input_metadata);
    }
    if let Command::FormatStdin { path } = &command {
        return formatting::execute_stdin(path);
    }
    if matches!(command, Command::Help | Command::Version) {
        let text = if command == Command::Help {
            HELP
        } else {
            VERSION
        };
        return if write_stdout(text).is_ok() { 0 } else { 74 };
    }
    let (file, json_output) = match &command {
        Command::Syntax { file, json }
        | Command::Check { file, json }
        | Command::Format { file, json, .. }
        | Command::Build { file, json, .. }
        | Command::Run { file, json, .. }
        | Command::Explain { file, json }
        | Command::Reference { file, json, .. }
        | Command::Inspect {
            target: launch_policy::Target::File(file),
            json,
        }
        | Command::Plan {
            target: launch_policy::Target::File(file),
            json,
            ..
        } => (file, *json),
        _ => unreachable!(),
    };
    let reader = match File::open(file) {
        Ok(reader) => reader,
        Err(e) => {
            report(
                None,
                &[SourceError::Io(e).diagnostic(&file.to_string_lossy())],
                json_output,
            );
            return 1;
        }
    };
    let mut store = SourceStore::default();
    let source = match store.add_reader(
        file.to_string_lossy().into_owned(),
        reader,
        SourceLimit::default(),
    ) {
        Ok(source) => source,
        Err(e) => {
            report(None, &[e.diagnostic(&file.to_string_lossy())], json_output);
            return 1;
        }
    };
    if let Command::Format {
        check,
        stdout,
        json,
        ..
    } = &command
    {
        return formatting::execute_file(file, &source, *check, *stdout, *json, &standard_context);
    }
    if matches!(command, Command::Syntax { .. }) {
        return match rava_syntax::parse(&source) {
            Ok(_) => {
                if json_output
                    && write_stdout("{\"success\":true,\"syntax_only\":true,\"diagnostics\":[]}\n")
                        .is_err()
                {
                    return 74;
                }
                0
            }
            Err(errors) => {
                report(Some(&source), &errors, json_output);
                1
            }
        };
    }
    let parsed = rava_syntax::parse_recovering(&source);
    // A damaged module is analysed with the modules it imports, so a syntax error does not make
    // every imported name look missing.
    let imports = if parsed.complete().is_some() {
        !parsed.module.imports.is_empty()
    } else {
        !rava_syntax::parse_for_editor(&source)
            .module
            .imports
            .is_empty()
    };
    if parsed.complete().is_none() && !imports {
        let errors = rava_compiler::analyze(&source).diagnostics;
        report(Some(&source), &errors, json_output);
        return 1;
    }
    let imported = if !imports {
        None
    } else {
        match rava_compiler::package::Package::standalone_with_context(
            source.clone(),
            &standard_context,
        ) {
            Ok(package) => Some(package),
            Err(error) => {
                package::report_sources(&error.sources, &error.diagnostics, json_output);
                return 1;
            }
        }
    };
    let checked = if let Some(package) = &imported {
        package.compile(None)
    } else {
        rava_compiler::compile_parsed(
            &source,
            parsed.complete().expect("checked complete syntax").clone(),
        )
    };
    let program = match checked {
        Ok(program) => program,
        Err(errors) => {
            if let Some(package) = &imported {
                package::report_sources(&package.sources(), &errors, json_output);
            } else {
                report(Some(&source), &errors, json_output);
            }
            return 1;
        }
    };
    // A single file takes its authority from a launch policy or flags. An entry whose grant
    // parameters are all optional needs neither: each unbound label receives `absent`.
    let all_optional = launch_policy::entry_grants(&program).is_ok_and(|parameters| {
        !parameters.is_empty()
            && parameters
                .iter()
                .all(|(_, ty)| ty.starts_with("Option of "))
    });
    let launch = match &command {
        Command::Run { launch, .. } | Command::Reference { launch, .. }
            if !launch.is_empty() || all_optional =>
        {
            let parameters = match launch_policy::entry_grants(&program) {
                Ok(parameters) => parameters,
                Err(d) => {
                    report(Some(&source), &[d], json_output);
                    return 1;
                }
            };
            match launch.evaluate(&parameters) {
                Ok(evaluated) => Some(launch_policy::Launch {
                    forward: launch.arguments(),
                    selections: evaluated.selections,
                }),
                Err(error) => {
                    report(None, &[error.diagnostic("E_GRANT")], json_output);
                    return 1;
                }
            }
        }
        _ => None,
    };
    execute_compiled(
        command,
        &source,
        Compiled::Ordinary(&program),
        json_output,
        launch,
        input,
    )
}
enum Compiled<'a, 'package> {
    Ordinary(&'a rava_core::VerifiedProgram),
    Configured {
        program: &'a rava_compiler::package::ConfiguredProgram<'package>,
        locations: &'a rava_host::configuration_inputs::native_plan::NativeLocations,
        retained: usize,
        /// The admitted composition's archive, linked in place of the
        /// catalog runtime (Design 111).
        runtime: Option<&'a rava_host::configuration_inputs::composed_runtime::ComposedRuntime>,
    },
}
impl Compiled<'_, '_> {
    fn program(&self) -> &rava_core::VerifiedProgram {
        match self {
            Self::Ordinary(program) => program,
            Self::Configured { program, .. } => program.program(),
        }
    }
    fn configuration(&self) -> Option<&rava_source::configuration::CheckedConfiguration> {
        match self {
            Self::Ordinary(_) => None,
            Self::Configured { program, .. } => Some(program.configuration()),
        }
    }
    fn identify(&self, response: &mut serde_json::Value) {
        if let Some(configuration) = self.configuration() {
            response["configuration_digest"] = configuration.digest().as_str().into();
            response["configuration"] = json!(configuration.record().root_configuration);
            response["target"] = configuration.record().target.clone().into();
        }
    }
    fn build(
        &self,
        output: &std::path::Path,
        json: bool,
        extra: usize,
    ) -> Result<(), rava_codegen::BuildError> {
        let reporting = rava_codegen::Reporting {
            json,
            color: REPORT_COLOR.get(),
        };
        match self {
            Self::Ordinary(program) => {
                let tools = Toolchain::discover()?;
                rava_codegen::build_with_reporting(program, output, &tools, reporting)
            }
            Self::Configured {
                program,
                locations,
                retained,
                runtime,
            } => rava_codegen::build_configured_with_runtime(
                program,
                locations,
                output,
                reporting,
                &std::sync::atomic::AtomicBool::new(false),
                retained
                    .saturating_add(extra)
                    .checked_sub(locations.metadata_bytes())
                    .expect("complete configured caller includes native locations"),
                *runtime,
            ),
        }
    }
}
fn execute_compiled(
    command: Command,
    source: &SourceSnapshot,
    compiled: Compiled<'_, '_>,
    json_output: bool,
    launch: Option<launch_policy::Launch>,
    input: &[OsString],
) -> u8 {
    let program = compiled.program();
    match command {
        Command::Reference { .. } => reference::execute(
            program,
            source,
            json_output,
            launch.map(|l| l.selections).unwrap_or_default(),
            input,
        ),
        Command::Inspect { .. } | Command::Plan { .. } => {
            let description = match rava_compiler::permissions::permission_description(program) {
                Ok(description) => description,
                Err(d) => {
                    report(Some(source), &[d], json_output);
                    return 1;
                }
            };
            match &command {
                Command::Plan { launch, .. } => {
                    launch_policy::print_plan(&description, launch, json_output)
                }
                _ => launch_policy::print_description(&description, json_output),
            }
        }
        Command::Check { .. } => {
            // An entry's @grant lines name its grant arguments; check them here too.
            if let Err(d) = rava_compiler::permissions::check_grant_purposes(program) {
                report(Some(source), &[d], json_output);
                return 1;
            }
            if json_output {
                let mut response =
                    json!({"success":true,"profile":"M06-04-tasks","diagnostics":[]});
                compiled.identify(&mut response);
                if write_stdout(&format!("{response}\n")).is_err() {
                    return 74;
                }
            }
            0
        }
        Command::Explain { .. } => {
            let text = if json_output {
                let mut response = explanation::json_response(program, source);
                compiled.identify(&mut response);
                format!("{response}\n")
            } else {
                explanation::human(program, source)
            };
            if write_stdout(&text).is_ok() { 0 } else { 74 }
        }
        Command::Build { output, .. } => match compiled.build(&output, json_output, 0) {
            Ok(()) => {
                if json_output {
                    let mut response = json!({"success":true,"output":output.to_string_lossy(),"profile":"M06-04-tasks","native_optimization":rava_codegen::NATIVE_OPTIMIZATION});
                    compiled.identify(&mut response);
                    if write_stdout(&format!("{response}\n")).is_err() {
                        return 74;
                    }
                }
                0
            }
            Err(e) => build_error(e, json_output, program),
        },
        Command::Run { .. } => {
            let directory = match TemporaryDirectory::create_with_reporting(
                &std::env::temp_dir(),
                rava_codegen::Reporting {
                    json: json_output,
                    color: REPORT_COLOR.get(),
                },
            ) {
                Ok(d) => d,
                Err(e) => return build_error(e, json_output, program),
            };
            let output = directory.path().join("application");
            let extra =
                directory.metadata_bytes() + std::mem::size_of::<PathBuf>() + output.capacity();
            if let Err(e) = compiled.build(&output, json_output, extra) {
                return build_error(e, json_output, program);
            }
            let mut process = Process::new(&output);
            process.env(
                "RAVA_DIAGNOSTICS_FORMAT",
                if json_output { "json" } else { "human" },
            );
            process.env("RAVA_DIAGNOSTICS_COLOR", REPORT_COLOR.get().name());
            if let Some(launch) = launch {
                process.args(launch.forward);
            }
            if !input.is_empty() {
                process.arg("--").args(input);
            }
            match rava_host::test_process::native_status(&mut process) {
                Ok(status) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::process::ExitStatusExt;
                        if let Some(signal) = status.signal() {
                            return u8::try_from(128 + signal).unwrap_or(1);
                        }
                    }
                    status
                        .code()
                        .and_then(|c| u8::try_from(c).ok())
                        .unwrap_or(1)
                }
                Err(e) => {
                    report(None, &[failures::launch(&output, &e)], json_output);
                    2
                }
            }
        }
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(args: &[&str]) -> Result<Command, UsageError> {
        parse_args(args.iter().map(OsString::from))
    }
    #[test]
    fn help_and_version() {
        assert_eq!(parse(&[]).unwrap(), Command::Help);
        assert_eq!(parse(&["-h"]).unwrap(), Command::Help);
        assert_eq!(parse(&["-V"]).unwrap(), Command::Version);
    }
    #[test]
    fn commands_and_paths() {
        assert!(matches!(
            parse(&["build", "path with spaces.rava", "--json", "-o", "output"]).unwrap(),
            Command::Build { json: true, .. }
        ));
        assert!(matches!(
            parse(&["check", "--", "-leading.rava"]).unwrap(),
            Command::Check { .. }
        ));
        assert_eq!(
            parse(&["format", "source.rava", "--check", "--json"]).unwrap(),
            Command::Format {
                file: PathBuf::from("source.rava"),
                check: true,
                stdout: false,
                json: true,
            }
        );
        assert!(matches!(
            parse(&["format", "source.rava", "--stdout"]).unwrap(),
            Command::Format { stdout: true, .. }
        ));
        assert_eq!(
            parse(&["format", "--stdin-filepath", "unsaved.rava"]).unwrap(),
            Command::FormatStdin {
                path: PathBuf::from("unsaved.rava"),
            }
        );
    }
    #[test]
    fn configured_options_retain_exact_rows_and_os_application_suffix() {
        let parsed = parse(&[
            "reference",
            "--toolchain",
            "--",
            "--configuration",
            "compact row",
            "--manifest",
            "rava.toml",
            "--",
            "",
            "--json",
            "--configuration",
        ])
        .unwrap();
        let Command::WithArguments { command, input } = parsed else {
            panic!("the application suffix is retained separately");
        };
        assert_eq!(input, ["", "--json", "--configuration"].map(OsString::from));
        let Command::Package {
            toolchain,
            configuration,
            ..
        } = *command
        else {
            panic!("configured manifest dispatch");
        };
        assert_eq!(toolchain.as_deref(), Some(std::path::Path::new("--")));
        assert_eq!(configuration.as_deref(), Some("compact row"));
        for action in ["doc", "test", "explain"] {
            let mut args = vec![
                action,
                "--manifest",
                "rava.toml",
                "--toolchain",
                "selected.json",
                "--configuration",
                "Compact",
            ];
            if action == "explain" {
                args.extend(["--json", "--metadata"]);
            }
            let Command::Tooling(options) = parse(&args).unwrap() else {
                panic!("configured tooling dispatch");
            };
            assert_eq!(options.configuration.as_deref(), Some("Compact"));
            assert_eq!(
                options.toolchain.as_deref(),
                Some(std::path::Path::new("selected.json"))
            );
        }
    }
    #[test]
    fn configured_options_require_manifest_selection_and_explicit_migration() {
        for args in [
            vec!["check", "file.rava", "--toolchain", "selected.json"],
            vec!["doc", "file.rava", "--toolchain", "selected.json"],
            vec!["test", "file.rava", "--configuration", "compact"],
            vec![
                "check",
                "--manifest",
                "rava.toml",
                "--configuration",
                "compact",
            ],
            vec!["lock", "--manifest", "rava.toml", "--migrate"],
            vec![
                "check",
                "--manifest",
                "rava.toml",
                "--toolchain",
                "selected.json",
                "--migrate",
            ],
            vec![
                "lock",
                "--manifest",
                "rava.toml",
                "--toolchain",
                "a",
                "--toolchain",
                "b",
            ],
            vec![
                "test",
                "--manifest",
                "rava.toml",
                "--toolchain",
                "a",
                "--configuration",
                "x",
                "--configuration",
                "x",
            ],
            vec![
                "doc",
                "--manifest",
                "rava.toml",
                "--toolchain",
                "a",
                "--configuration",
                "",
            ],
        ] {
            let error = parse(&args).unwrap_err();
            error.diagnostic().explanation.unwrap().validate().unwrap();
        }
        assert!(matches!(
            parse(&[
                "lock",
                "--manifest",
                "rava.toml",
                "--toolchain",
                "a",
                "--migrate"
            ])
            .unwrap(),
            Command::Package { migrate: true, .. }
        ));
    }
    #[test]
    fn public_library_configured_test_requires_supplied_launch_context() {
        let command = parse(&[
            "test",
            "--manifest",
            "/absent-configured-project/rava.toml",
            "--toolchain",
            "/absent-selection.json",
            "--json",
        ])
        .unwrap();
        assert!(command.test_launch_allowance().is_some());
        assert_eq!(execute(command), 1);
        let listed = parse(&[
            "test",
            "--manifest",
            "rava.toml",
            "--toolchain",
            "selected.json",
            "--list",
        ])
        .unwrap();
        assert!(listed.test_launch_allowance().is_none());
    }
    #[test]
    fn usage_errors() {
        for args in [
            vec!["unknown"],
            vec!["build", "file"],
            vec!["check"],
            vec!["run", "file", "extra"],
            vec!["check", "file", "--json", "--json"],
            vec!["run", "file", "-o", "out"],
            vec!["check", "file", "--stdout"],
            vec!["format", "--manifest", "rava.toml", "--stdout"],
            vec!["format", "file", "--check", "--check"],
            vec!["format", "file", "--check", "--stdout"],
            vec!["format", "--manifest", "rava.toml", "--grant", "x=y"],
            vec!["format", "--manifest", "rava.toml", "--locked"],
            vec!["format", "--stdin-filepath"],
            vec!["format", "file.rava", "--stdin-filepath", "file.rava"],
            vec!["format", "--stdin-filepath", "file.rava", "--json"],
            vec!["format", "--stdin-filepath", "file.rava", "--check"],
            vec!["format", "--stdin-filepath", "file.rava", "--stdout"],
        ] {
            let error = parse(&args).unwrap_err();
            error.diagnostic().explanation.unwrap().validate().unwrap();
        }
    }
    #[test]
    fn diagnostic_json_tracks_unicode() {
        let source = SourceStore::default()
            .add("α.rava", b"return true", SourceLimit::default())
            .unwrap();
        let d = Diagnostic::at(
            "E_TYPE",
            "R021",
            "expected Int",
            source.span(7..11).unwrap(),
        );
        let j = rava_diagnostics::diagnostic_json(&Sources::new([source.as_ref()]), &d);
        assert_eq!(j["labels"][0]["start"], 7);
        assert_eq!(j["labels"][0]["column"], 8);
    }
}

#[cfg(test)]
mod terminal_tests {
    #[test]
    fn control_and_directional_text_is_visible() {
        assert_eq!(
            super::terminal_text("name\x1b[2J\n\u{202e}.rava"),
            "name\\u{1b}[2J\\u{a}\\u{202e}.rava"
        );
        assert_eq!(super::terminal_text("ação α 😀"), "ação α 😀");
        assert!(super::terminal_text(&"x".repeat(10000)).chars().count() <= 4097);
    }
}
