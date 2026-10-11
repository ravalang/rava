//! Split run/reference tool arguments from the exact OS-byte application suffix.
use std::ffi::OsString;

/// Run this before every option prepass, including global color/help handling.
/// The returned prefix retains the old literal filename separator unchanged.
pub(crate) fn split_application_arguments(
    mut args: Vec<OsString>,
) -> (Vec<OsString>, Vec<OsString>) {
    let Some(command) = args
        .iter()
        .position(|arg| !arg.to_string_lossy().starts_with("--color="))
    else {
        return (args, Vec::new());
    };
    if args[command] != "run" && args[command] != "reference" && args[command] != "launch" {
        return (args, Vec::new());
    }
    let mut selector = false;
    let mut literal = false;
    let mut index = command + 1;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--" {
            if selector {
                let application = args.split_off(index + 1);
                args.pop();
                return (args, application);
            }
            // Even a following token spelled `--` is the escaped FILE operand.
            literal = true;
            if index + 1 < args.len() {
                selector = true;
                index += 2;
                continue;
            }
        } else if literal {
            selector = true;
        } else if arg == "--manifest" {
            if index + 1 < args.len() {
                selector = true;
                index += 2;
                continue;
            }
        } else if [
            "--entry",
            "--grant",
            "--grants",
            "--read",
            "--write",
            "-o",
            "--stdin-filepath",
            "--toolchain",
            "--configuration",
            "--native-policy",
            "--native-output-root",
        ]
        .iter()
        .any(|option| arg == option)
        {
            // Retain invalid command/option combinations for the ordinary parser;
            // their value is still not a FILE selector or delimiter.
            index += 2;
            continue;
        } else if !arg.as_encoded_bytes().starts_with(b"-") {
            selector = true;
        }
        index += 1;
    }
    (args, Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn split(input: &[&str]) -> (Vec<OsString>, Vec<OsString>) {
        split_application_arguments(input.iter().map(OsString::from).collect())
    }
    fn os(input: &[&str]) -> Vec<OsString> {
        input.iter().map(OsString::from).collect()
    }

    #[test]
    fn suffix_preserves_every_tool_looking_value_once() {
        let (tool, app) = split(&[
            "run",
            "program.rava",
            "--",
            "",
            "--",
            "--json",
            "--grant",
            "--help",
            "--color=never",
        ]);
        assert_eq!(tool, os(&["run", "program.rava"]));
        assert_eq!(
            app,
            os(&["", "--", "--json", "--grant", "--help", "--color=never"])
        );
    }
    #[test]
    fn literal_selectors_including_separator_retain_old_prefix() {
        for filename in ["-input.rava", "--", "--manifest", "normal.rava"] {
            let (tool, app) = split(&["reference", "--", filename, "--", "--help"]);
            assert_eq!(tool, os(&["reference", "--", filename]));
            assert_eq!(app, os(&["--help"]));
            assert_eq!(
                split(&["run", "--", filename]),
                (os(&["run", "--", filename]), vec![])
            );
        }
    }
    #[test]
    fn manifest_and_option_values_are_consumed_before_delimiters() {
        assert_eq!(
            split(&[
                "run",
                "--entry",
                "--",
                "--manifest",
                "rava.toml",
                "--json",
                "--",
                "data"
            ]),
            (
                os(&["run", "--entry", "--", "--manifest", "rava.toml", "--json"]),
                os(&["data"])
            )
        );
        assert_eq!(
            split(&[
                "--color=never",
                "reference",
                "--manifest",
                "--",
                "--",
                "data"
            ]),
            (
                os(&["--color=never", "reference", "--manifest", "--"]),
                os(&["data"])
            )
        );
    }
    #[test]
    fn unrelated_commands_and_incomplete_invocations_are_untouched() {
        for input in [
            vec!["check", "--", "file", "extra"],
            vec!["build", "file", "--", "--help"],
            vec!["run", "--"],
            vec!["run", "--manifest"],
        ] {
            assert_eq!(split(&input), (os(&input), vec![]));
        }
    }
    #[test]
    fn suffix_retains_non_utf8_bytes() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let bytes = vec![0xff, b'=', b'x'];
        let (_, app) = split_application_arguments(vec![
            "run".into(),
            "file".into(),
            "--".into(),
            OsString::from_vec(bytes.clone()),
        ]);
        assert_eq!(app[0].as_bytes(), bytes);
    }
}
