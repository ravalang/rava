//! URL and HTTP values through reference and actual native execution.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;

#[test]
fn protocol_public_values_errors_and_unicode_agree_between_engines() {
    let fixture = strings::Fixture::new();
    let case: serde_json::Value = serde_json::from_str(include_str!(
        "../../rava-compiler/tests/fixtures/standard-protocols.json"
    ))
    .unwrap();
    for result in fixture.both(case["source"].as_str().unwrap(), Default::default(), &[]) {
        assert_eq!(result.unwrap(), case["output"].as_str().unwrap());
    }
}
#[test]
fn protocol_encoders_check_the_complete_string_boundary() {
    let fixture = strings::Fixture::new();
    for (source, expected, length) in [
        (
            "import Rava.Url as Urls\ndef main() ret String =\n  return call Urls.percent encode string(from: \"  \", set: Urls.EncodeSet.Component)\n",
            "%20%20\n",
            6,
        ),
        (
            "import Rava.Url as Urls\ndef main() ret String =\n  return call Urls.encode form(from: [(\"a\", \"  \")])\n",
            "a=++\n",
            4,
        ),
    ] {
        for maximum in [length - 1, length] {
            let mut config = rava_reference::Config::default();
            config.budgets.string_bytes = maximum;
            for result in fixture.both(
                source,
                config,
                &[("RAVA_MAX_STRING_BYTES", &maximum.to_string())],
            ) {
                if maximum == length {
                    assert_eq!(result.unwrap(), expected)
                } else {
                    assert!(result.unwrap_err().contains("String bytes"))
                }
            }
        }
    }
}

#[test]
fn protocol_url_mutations_preflight_the_whole_result() {
    let source = "import Rava.Url as Urls\ndef main() ret Bool =\n  when call Urls.parse url(from: \"https://a/x\")\n    is imperfect with issue then\n      return false\n    is perfect with url then\n      when call Urls.append path segment(to: url, segment: \"y\")\n        is imperfect with issue then\n          return false\n        is perfect with result then\n          return true\n";
    let fixture = strings::Fixture::new();
    for maximum in [12, 13] {
        let mut config = rava_reference::Config::default();
        config.budgets.string_bytes = maximum;
        for result in fixture.both(
            source,
            config,
            &[("RAVA_MAX_STRING_BYTES", &maximum.to_string())],
        ) {
            if maximum == 13 {
                assert_eq!(result.unwrap(), "true\n")
            } else {
                assert!(result.unwrap_err().contains("String bytes"))
            }
        }
    }
}

#[test]
fn accepted_protocol_examples_run_on_both_engines() {
    use std::{fs, path::PathBuf, process::Command};
    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let folder =
        Folder(std::env::temp_dir().join(format!("rava-protocol-examples-{}", std::process::id())));
    fs::create_dir(&folder.0).unwrap();
    let standard = folder.0.join("standard");
    rava_stdlib::write_payload(&standard).unwrap();
    fs::write(
        folder.0.join("rava.toml"),
        include_str!("../../../examples/packages/protocol-values/rava.toml"),
    )
    .unwrap();
    let sources = [
        include_str!("../../../examples/packages/protocol-values/example1.rava"),
        include_str!("../../../examples/packages/protocol-values/example2.rava"),
        include_str!("../../../examples/packages/protocol-values/example3.rava"),
        include_str!("../../../examples/packages/protocol-values/example4.rava"),
    ];
    for (i, source) in sources.iter().enumerate() {
        fs::write(folder.0.join(format!("example{}.rava", i + 1)), source).unwrap();
    }
    let outputs = [
        "https://api.example.com/v1/search%20results?q=caf%C3%A9+%26+cr%C3%A8me&page=2 from https://api.example.com\n",
        "https [::1] 8443 intro; mailto no host no port no fragment; http xn--r8jz45g.jp 80 no fragment\n",
        "https://docs.example.org/api/v2?x=1; not an https document; credentials in url; invalid character at 21\n",
        "session=abc123; theme=dark | session, theme | value invalid at 1 | content-type | name invalid at 7\n",
    ];
    for (i, expected) in outputs.iter().enumerate() {
        for engine in ["reference", "run"] {
            let output = Command::new(env!("CARGO_BIN_EXE_rava"))
                .arg(engine)
                .arg("--manifest")
                .arg(folder.0.join("rava.toml"))
                .args(["--entry", &format!("Example{}.main", i + 1)])
                .env("RAVA_STANDARD_LIBRARY", &standard)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{engine}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(String::from_utf8(output.stdout).unwrap(), *expected);
        }
    }
}
