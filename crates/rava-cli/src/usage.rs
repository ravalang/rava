//! Command-line failures retain the violated option relationship.
use rava_diagnostics::Color;
use rava_source::{
    Diagnostic,
    diagnostic::{Explanation, FactValue, Reason},
};

const COMMANDS: &[&str] = &[
    "init",
    "check",
    "build",
    "run",
    "explain",
    "reference",
    "lock",
    "parse",
    "format",
    "primitives",
];
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Problem {
    UnknownCommand(String),
    CommandEncoding,
    UnknownOption {
        command: String,
        option: String,
    },
    Duplicate(String),
    MissingValue {
        option: String,
        value: String,
    },
    Choice {
        option: String,
        choices: Vec<String>,
    },
    CommandOnly {
        option: String,
        commands: Vec<String>,
    },
    Exclusive(Vec<String>),
    SourceCount,
    MissingSource,
    RequiresManifest,
    LockedSyntax,
    FormatStdin,
    CatalogOptions,
}
#[derive(Debug, Eq, PartialEq)]
pub struct UsageError {
    pub problem: Problem,
    pub color: Color,
}
impl From<Problem> for UsageError {
    fn from(problem: Problem) -> Self {
        Self {
            problem,
            color: Color::Auto,
        }
    }
}
impl UsageError {
    pub fn duplicate(option: &str) -> Self {
        Problem::Duplicate(option.into()).into()
    }
    pub fn missing(option: &str, value: &str) -> Self {
        Problem::MissingValue {
            option: option.into(),
            value: value.into(),
        }
        .into()
    }
    pub fn choice(option: &str, choices: &[&str]) -> Self {
        Problem::Choice {
            option: option.into(),
            choices: choices.iter().map(|s| (*s).into()).collect(),
        }
        .into()
    }
    pub fn only(option: &str, commands: &[&str]) -> Self {
        Problem::CommandOnly {
            option: option.into(),
            commands: commands.iter().map(|s| (*s).into()).collect(),
        }
        .into()
    }
    pub fn exclusive(options: &[&str]) -> Self {
        Problem::Exclusive(options.iter().map(|s| (*s).into()).collect()).into()
    }
    pub fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }
    pub fn diagnostic(&self) -> Diagnostic {
        let (reason, name, message, requirement, examples) = match &self.problem {
            Problem::UnknownCommand(name) => (Reason::UsageCommand, name.clone(), format!("`{name}` is not a Rava command."), "Choose a command for the operation you want to perform.".into(), COMMANDS.iter().map(|s| (*s).into()).collect()),
            Problem::CommandEncoding => (Reason::UsageCommand, "command".into(), "The command name is not valid UTF-8.".into(), "Command names use UTF-8 text.".into(), COMMANDS.iter().map(|s| (*s).into()).collect()),
            Problem::UnknownOption { command, option } => (Reason::UsageOption, option.clone(), format!("`{option}` is not an option for `rava {command}`."), "Use an option shown by `rava --help`; put `--` before a file name that starts with `-`.".into(), vec![]),
            Problem::Duplicate(option) => (Reason::UsageDuplicate, option.clone(), format!("`{option}` was supplied more than once."), "Keep one occurrence of this option.".into(), vec![]),
            Problem::MissingValue { option, value } => (Reason::UsageValue, option.clone(), format!("`{option}` needs {value}."), format!("Supply {value} immediately after `{option}`."), vec![]),
            Problem::Choice { option, choices } => (Reason::UsageValue, option.clone(), format!("`{option}` needs one of its supported values."), format!("Choose {}.", choices.iter().map(|s|format!("`{s}`")).collect::<Vec<_>>().join(", ")), choices.clone()),
            Problem::CommandOnly { option, commands } => (Reason::UsageRelationship, option.clone(), format!("`{option}` is available with {}.", commands.iter().map(|s|format!("`rava {s}`")).collect::<Vec<_>>().join(", ")), "Use this option with one of those commands.".into(), commands.clone()),
            Problem::Exclusive(options) => (Reason::UsageRelationship, options.join(", "), "These command-line choices cannot be used together.".into(), format!("Choose one of: {}.", options.iter().map(|s|format!("`{s}`")).collect::<Vec<_>>().join(", ")), options.clone()),
            Problem::SourceCount => (Reason::UsageInput, "FILE".into(), "This command accepts one source file.".into(), "Supply one FILE, or use `--manifest PATH` for a package.".into(), vec![]),
            Problem::MissingSource => (Reason::UsageInput, "FILE".into(), "Which source file should Rava use?".into(), "Supply a .rava file path after the command, or select a package with `--manifest PATH`.".into(), vec![]),
            Problem::RequiresManifest => (Reason::UsageRelationship, "--manifest".into(), "This operation needs a package manifest.".into(), "Add `--manifest PATH` to use package entries, grants, or locks.".into(), vec![]),
            Problem::LockedSyntax => (Reason::UsageRelationship, "--locked".into(), "`--locked` checks an existing lock against semantic package analysis.".into(), "Use `rava check --manifest PATH --locked` to verify it, or `rava lock --manifest PATH` to refresh it.".into(), vec![]),
            Problem::FormatStdin => (Reason::UsageRelationship, "--stdin-filepath".into(), "Formatting standard input accepts only its logical source path.".into(), "Use `rava format --stdin-filepath PATH` and send the source on standard input.".into(), vec![]),
            Problem::CatalogOptions => (Reason::UsageRelationship, "primitives".into(), "The primitive catalog accepts only `--json`.".into(), "Use `rava primitives` or `rava primitives --json`.".into(), vec![]),
        };
        let mut e = Explanation::new(reason);
        e.fact(
            FactValue::Name {
                spelling: name,
                namespace: "command line".into(),
            },
            None,
        );
        e.fact(
            FactValue::Requirement {
                rule: "R072".into(),
                detail: requirement.clone(),
            },
            None,
        );
        e.fact(
            FactValue::Alternatives {
                namespace: "command-line choice".into(),
                owner: None,
                names: examples,
            },
            None,
        );
        let mut d = Diagnostic::error("E_USAGE", message).explained(e);
        d.rule = Some("R072");
        d.notes.push(requirement);
        d.notes
            .push("Run `rava --help` to see the command forms.".into());
        d
    }
}
impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.diagnostic().message.fmt(f)
    }
}
impl std::error::Error for UsageError {}
