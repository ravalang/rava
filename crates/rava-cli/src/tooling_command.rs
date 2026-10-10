//! Exact command forms for documentation and isolated test execution.
use super::{UsageError, UsageProblem};
use std::{ffi::OsString, path::PathBuf};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Doc,
    Test,
    Metadata,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selector {
    File(PathBuf),
    Manifest(PathBuf),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub action: Action,
    pub selector: Selector,
    pub json: bool,
    pub locked: bool,
    pub list: bool,
    pub doc_tests: bool,
    pub entry: Option<String>,
    pub grants: Vec<String>,
    pub reference: bool,
    pub timeout_ms: u64,
    pub toolchain: Option<PathBuf>,
    pub configuration: Option<String>,
}
impl Options {
    pub(super) fn metadata_bytes(&self) -> usize {
        let selector = match &self.selector {
            Selector::File(path) | Selector::Manifest(path) => path.capacity(),
        };
        std::mem::size_of::<Self>()
            + selector
            + self.toolchain.as_ref().map_or(0, PathBuf::capacity)
            + self.configuration.as_ref().map_or(0, String::capacity)
            + self.entry.as_ref().map_or(0, String::capacity)
            + self.grants.capacity() * std::mem::size_of::<String>()
            + self.grants.iter().map(String::capacity).sum::<usize>()
    }
}
pub fn parse(args: &[OsString]) -> Result<Options, UsageError> {
    let action = match args[0].to_str() {
        Some("doc") => Action::Doc,
        Some("explain") => Action::Metadata,
        _ => Action::Test,
    };
    let name = match action {
        Action::Doc => "doc",
        Action::Test => "test",
        Action::Metadata => "explain",
    };
    let mut file = None;
    let mut manifest = None;
    let mut entry = None;
    let mut grants = Vec::new();
    let mut json = false;
    let mut locked = false;
    let mut toolchain = None;
    let mut configuration = None;
    let mut list = false;
    let mut doc_tests = false;
    let mut reference = false;
    let mut timeout = None;
    let mut literal = false;
    let mut metadata = false;
    let mut seen = std::collections::BTreeSet::new();
    let mut args = args[1..].iter();
    while let Some(arg) = args.next() {
        if !literal && arg == "--" {
            literal = true;
            continue;
        }
        if !literal && arg.as_encoded_bytes().starts_with(b"-") {
            let option = arg.to_str().ok_or_else(|| {
                UsageError::from(UsageProblem::UnknownOption {
                    command: name.into(),
                    option: arg.to_string_lossy().into_owned(),
                })
            })?;
            if option != "--grant" && !seen.insert(option) {
                return Err(UsageError::duplicate(option));
            }
            match option {
                "--manifest" => {
                    manifest =
                        Some(PathBuf::from(args.next().ok_or_else(|| {
                            UsageError::missing(option, "a manifest path")
                        })?))
                }
                "--json" => json = true,
                "--toolchain" => {
                    toolchain =
                        Some(PathBuf::from(args.next().ok_or_else(|| {
                            UsageError::missing(option, "a selection file")
                        })?));
                }
                "--configuration" => {
                    configuration = Some(
                        args.next()
                            .and_then(|name| name.to_str())
                            .filter(|name| !name.is_empty())
                            .ok_or_else(|| UsageError::missing(option, "an exact UTF-8 row name"))?
                            .to_owned(),
                    );
                }
                "--metadata" if action == Action::Metadata => metadata = true,
                "--locked" => locked = true,
                "--list" | "--doc" | "--reference" | "--entry" | "--grant" | "--timeout-ms"
                    if action != Action::Test =>
                {
                    return Err(UsageError::only(option, &["test"]));
                }
                "--list" => list = true,
                "--doc" => doc_tests = true,
                "--reference" => reference = true,
                "--entry" | "--grant" => {
                    let text = args
                        .next()
                        .and_then(|v| v.to_str())
                        .ok_or_else(|| UsageError::missing(option, "an exact UTF-8 name"))?
                        .to_owned();
                    if option == "--entry" {
                        entry = Some(text)
                    } else {
                        grants.push(text)
                    }
                }
                "--timeout-ms" => {
                    let value = args.next().and_then(|v| v.to_str()).ok_or_else(|| {
                        UsageError::missing(option, "an integer from 1 to 3600000")
                    })?;
                    timeout = Some(
                        value
                            .parse::<u64>()
                            .ok()
                            .filter(|_| {
                                !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
                            })
                            .filter(|v| (1..=3_600_000).contains(v))
                            .ok_or_else(|| {
                                UsageError::choice(option, &["an integer from 1 to 3600000"])
                            })?,
                    );
                }
                _ => {
                    return Err(UsageProblem::UnknownOption {
                        command: name.into(),
                        option: option.into(),
                    }
                    .into());
                }
            }
        } else if file.replace(PathBuf::from(arg)).is_some() {
            return Err(UsageProblem::SourceCount.into());
        }
    }
    let selector = match (file, manifest) {
        (Some(_), Some(_)) => return Err(UsageError::exclusive(&["FILE", "--manifest"])),
        (Some(file), None) => Selector::File(file),
        (None, Some(manifest)) => Selector::Manifest(manifest),
        _ => return Err(UsageProblem::MissingSource.into()),
    };
    if action == Action::Metadata && (!metadata || !json) {
        return Err(UsageError::missing("--metadata", "--json"));
    }
    if (locked || toolchain.is_some() || configuration.is_some())
        && matches!(selector, Selector::File(_))
    {
        return Err(UsageProblem::RequiresManifest.into());
    }
    if configuration.is_some() && toolchain.is_none() {
        return Err(UsageError::missing("--configuration", "--toolchain FILE"));
    }
    if list && (reference || timeout.is_some()) {
        return Err(UsageError::exclusive(&[
            "--list",
            "--reference or --timeout-ms",
        ]));
    }
    if doc_tests && (list || entry.is_some() || !grants.is_empty()) {
        return Err(UsageError::exclusive(&[
            "--doc",
            "--list, --entry or --grant",
        ]));
    }
    if !grants.is_empty() && entry.is_none() {
        return Err(UsageError::missing("--grant", "one --entry selection"));
    }
    if !grants.is_empty() && matches!(selector, Selector::File(_)) {
        return Err(UsageProblem::RequiresManifest.into());
    }
    Ok(Options {
        action,
        selector,
        json,
        locked,
        list,
        doc_tests,
        entry,
        grants,
        reference,
        timeout_ms: timeout.unwrap_or(30_000),
        toolchain,
        configuration,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn options(input: &[&str]) -> Result<Options, UsageError> {
        parse(&input.iter().map(OsString::from).collect::<Vec<_>>())
    }
    #[test]
    fn exact_selection_and_deadlines() {
        let o = options(&[
            "test",
            "--manifest",
            "p/rava.toml",
            "--entry",
            "Checks.positive result",
            "--grant",
            "files=fixtures",
            "--reference",
            "--timeout-ms",
            "1",
            "--json",
        ])
        .unwrap();
        assert_eq!(o.entry.as_deref(), Some("Checks.positive result"));
        assert_eq!(o.timeout_ms, 1);
        assert!(o.reference && o.json);
        assert_eq!(o.grants, ["files=fixtures"]);
        assert_eq!(
            options(&["test", "--", "--json"]).unwrap().selector,
            Selector::File("--json".into())
        );
        assert_eq!(
            options(&["doc", "program.rava"]).unwrap().timeout_ms,
            30_000
        );
    }
    #[test]
    fn invalid_combinations_remain_usage_errors() {
        for input in [
            vec!["test"],
            vec!["test", "a", "b"],
            vec!["test", "a", "--json", "--json"],
            vec!["doc", "a", "--list"],
            vec!["test", "a", "--list", "--reference"],
            vec!["test", "a", "--list", "--timeout-ms", "1"],
            vec!["test", "a", "--doc", "--entry", "main"],
            vec!["test", "a", "--locked"],
            vec!["test", "--manifest", "m", "--grant", "f=g"],
            vec!["test", "a", "--timeout-ms", "0"],
            vec!["test", "a", "--timeout-ms", "3600001"],
            vec!["test", "a", "--timeout-ms", "+1"],
        ] {
            assert!(options(&input).is_err(), "{input:?}");
        }
    }
}
