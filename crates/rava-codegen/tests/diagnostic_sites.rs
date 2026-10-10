use rava_diagnostics::native::Table;
use rava_source::{SourceLimit, SourceStore};
use std::process::Command;

fn compile(text: &str) -> rava_core::VerifiedProgram {
    let source = SourceStore::default()
        .add("original.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source).unwrap()
}
fn table(ir: &str) -> Table {
    let line = ir
        .lines()
        .find(|l| l.starts_with("@rava_diagnostic_table ="))
        .unwrap();
    let encoded = line.split("c\"").nth(1).unwrap().split('"').next().unwrap();
    let mut bytes = Vec::new();
    let mut index = 0;
    while index < encoded.len() {
        if encoded.as_bytes()[index] == b'\\' {
            bytes.push(u8::from_str_radix(&encoded[index + 1..index + 3], 16).unwrap());
            index += 3;
        } else {
            bytes.push(encoded.as_bytes()[index]);
            index += 1;
        }
    }
    Table::decode(&bytes).unwrap()
}
const PROGRAM: &str = "# café 🌱\r\ndef multiply(value of Int, by factor of Int) ret Int =\r\n  return value times factor\r\ndef main() ret Int =\r\n  let product be call multiply(value: 12, by: 12)\r\n  return product plus 0\r\n";

#[test]
fn native_grant_failures_preserve_the_same_authority_facts_as_reference() {
    let program = compile("def main(using clock of Clock) ret Int =\n  return 42\n");
    let artifact = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let executable = artifact.path().join("grant-program");
    let profile = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    rava_codegen::build(
        &program,
        &executable,
        &rava_codegen::Toolchain {
            clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
            runtime: profile.join("librava_runtime.a"),
        },
    )
    .unwrap();
    let manifest = artifact.path().join("rava.toml");
    std::fs::write(&manifest, "[grants.cells]\nkind='state'\nmaximum_cells=2\n").unwrap();
    let output = Command::new(&executable)
        .arg("--manifest")
        .arg(&manifest)
        .args(["--grant", "using=cells"])
        .env("RAVA_DIAGNOSTICS_FORMAT", "json")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let json: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    let d = &json["diagnostics"][0];
    assert_eq!(d["code"], "E_GRANT");
    assert_eq!(d["explanation"]["reason"], "authority.grant_validity");
    let authority = d["explanation"]["facts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["value"]["kind"] == "authority")
        .unwrap();
    assert_eq!(authority["value"]["required"], "Clock");
    assert_eq!(authority["value"]["available"], "State");
    let mut host = rava_host::Host::memory();
    let grant = host
        .grant(rava_host::Request {
            file_policy: None,
            name: "cells".into(),
            kind: rava_host::Kind::State,
            maximum: 2,
            persistence: rava_host::Persistence::Written,
            root: None,
            provider: None,
        })
        .unwrap();
    let failure = rava_reference::execute_with_host(
        &program,
        rava_reference::Config::default(),
        host,
        vec![grant],
    )
    .unwrap_err();
    let reference = failure.diagnostic(&program);
    assert_eq!(
        reference.explanation.as_ref().unwrap().reason.id(),
        "authority.grant_validity"
    );
    let reference =
        rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &reference);
    let reference = reference["explanation"]["facts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["value"]["kind"] == "authority")
        .unwrap();
    assert_eq!(reference["value"], authority["value"]);
}

#[test]
fn compiled_sites_keep_original_bytes_and_bounded_excerpts() {
    let core = compile(PROGRAM);
    let ir = rava_codegen::emit(&core).unwrap();
    let table = table(&ir);
    let site = table.sites.iter().find(|s| s.operation == "times").unwrap();
    assert_eq!(&PROGRAM[site.bytes.clone()], "value times factor");
    assert_eq!(site.start.line, 3);
    assert_eq!(site.start.scalar_column, 10);
    assert_eq!(table.sources[site.source].bytes, PROGRAM.len());
    assert_eq!(table.sources[site.source].name, "original.rava");
    assert_eq!(table.sources[site.source].hash.len(), 64);
    let registration = ir.find("call void @rava_diagnostics_register_v1").unwrap();
    assert!(registration < ir.find("call void @rava_init()").unwrap());
    for line in ir.lines().collect::<Vec<_>>().windows(2) {
        if line[0].contains(" = call fastcc i64 @rava_fn_") {
            assert!(line[1].contains("rava_diagnostics_site_v1") || line[1].contains("ret i64"));
        }
    }
}
#[test]
fn metadata_rejects_unknown_versions_bad_sources_and_invalid_ranges() {
    let ir = rava_codegen::emit(&compile(PROGRAM)).unwrap();
    let table = table(&ir);
    for change in 0..5 {
        let mut value = serde_json::to_value(&table).unwrap();
        match change {
            0 => value["version"] = 2.into(),
            1 => value["sites"][0]["source"] = 999.into(),
            2 => value["sites"][0]["bytes"]["end"] = 99999.into(),
            3 => value["sites"][0]["excerpt"]["first"]["mark"]["end"] = 99999.into(),
            _ => value["sources"][0]["hash"] = "not a hash".into(),
        }
        assert!(Table::decode(&serde_json::to_vec(&value).unwrap()).is_err());
    }
}

#[test]
fn compact_and_legacy_tables_preserve_every_field_and_reject_corrupt_pool_references() {
    let legacy = table(&rava_codegen::emit(&compile(PROGRAM)).unwrap());
    let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
    let compact = legacy.encode().unwrap();
    assert!(compact.len() * 2 < legacy_bytes.len());
    assert_eq!(
        serde_json::to_value(Table::decode(&compact).unwrap()).unwrap(),
        serde_json::to_value(Table::decode(&legacy_bytes).unwrap()).unwrap()
    );
    for change in 0..5 {
        let mut value: serde_json::Value = serde_json::from_slice(&compact).unwrap();
        match change {
            0 => value["version"] = 99.into(),
            1 => value["sites"][0][0][11] = 999999.into(),
            2 => value["sites"][0][0][0] = 999999.into(),
            3 => value["sites"][0][1][5] = 8.into(),
            _ => value["sites"][0][1][3] = 999999.into(),
        }
        assert!(Table::decode(&serde_json::to_vec(&value).unwrap()).is_err());
    }
}
#[test]
fn long_source_lines_keep_focus_inside_the_metadata_budget() {
    let source = format!(
        "def main() ret Int =\n  return {}255 plus 1\n",
        " ".repeat(10000)
    );
    let table = table(&rava_codegen::emit(&compile(&source)).unwrap());
    let site = table.sites.iter().find(|s| s.operation == "plus").unwrap();
    assert!(site.excerpt.first.source.contains("255 plus 1"));
    assert!(site.excerpt.first.source.chars().count() <= rava_diagnostics::MAX_FIELD);
}

#[test]
fn direct_native_failure_and_reference_share_reason_and_source() {
    let program = compile(PROGRAM);
    let artifact = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let executable = artifact.path().join("diagnostic-program");
    let profile = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let toolchain = rava_codegen::Toolchain {
        clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
        runtime: profile.join("librava_runtime.a"),
    };
    // The workspace verification gate builds the paired runtime archive first.
    rava_codegen::build(&program, &executable, &toolchain).unwrap();
    std::fs::write(
        artifact.path().join("original.rava"),
        "changed after compilation\n",
    )
    .unwrap();
    let run = |format: &str, color: &str| {
        Command::new(&executable)
            .current_dir(artifact.path())
            .env("RAVA_MAX_BITS", "4")
            .env("RAVA_DIAGNOSTICS_FORMAT", format)
            .env("RAVA_DIAGNOSTICS_COLOR", color)
            .env("TERM", "dumb")
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    };
    let native = run("json", "always");
    assert_eq!(native.status.code(), Some(70));
    assert!(native.stdout.is_empty());
    assert!(!native.stderr.contains(&27));
    let json: serde_json::Value = serde_json::from_slice(&native.stderr).unwrap();
    let diagnostic = &json["diagnostics"][0];
    assert_eq!(diagnostic["code"], "E_HOST_RUNTIME");
    assert_eq!(diagnostic["explanation"]["reason"], "runtime.limit");
    assert_eq!(diagnostic["labels"][0]["line"], 3);
    assert_eq!(diagnostic["native_site"]["operation"], "times");
    let plain = String::from_utf8(run("human", "never").stderr).unwrap();
    assert!(
        plain.contains(
            "`times` exceeds the integer multiplication work bits limit: 8 required, 5 allowed."
        ),
        "{plain}"
    );
    assert!(plain.ends_with("original.rava · line 3\n"), "{plain}");
    let styled = String::from_utf8(run("human", "always").stderr).unwrap();
    assert!(styled.contains("\x1b[1m"));
    assert!(styled.contains("\x1b[31m"));
    let mut stripped = String::new();
    let mut escape = false;
    for ch in styled.chars() {
        if ch == '\x1b' {
            escape = true;
        } else if escape {
            if ch == 'm' {
                escape = false;
            }
        } else {
            stripped.push(ch);
        }
    }
    assert_eq!(stripped, plain);
    let auto = run("human", "auto");
    assert_eq!(auto.stderr, plain.as_bytes());
    let invalid = run("invalid", "always");
    assert_eq!(invalid.status.code(), Some(2));
    assert!(!invalid.stderr.contains(&27));
    let invalid_budget = Command::new(&executable)
        .env("RAVA_MAX_BITS", "0")
        .env("RAVA_DIAGNOSTICS_FORMAT", "json")
        .output()
        .unwrap();
    assert_eq!(invalid_budget.status.code(), Some(70));
    let budget: serde_json::Value = serde_json::from_slice(&invalid_budget.stderr).unwrap();
    assert_eq!(
        budget["diagnostics"][0]["explanation"]["reason"],
        "tools.configuration_number"
    );
    assert_eq!(budget["diagnostics"][0]["code"], "E_HOST_RUNTIME");
    assert!(
        budget["diagnostics"][0]["labels"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    #[cfg(unix)]
    {
        let (reader, writer) = std::os::unix::net::UnixStream::pair().unwrap();
        drop(reader);
        let writer: std::os::fd::OwnedFd = writer.into();
        let output = Command::new(&executable)
            .env("RAVA_DIAGNOSTICS_FORMAT", "json")
            .stdout(std::process::Stdio::from(writer))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(74));
        let data: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(
            data["diagnostics"][0]["explanation"]["reason"],
            "tools.output_failure"
        );
        assert_eq!(data["diagnostics"][0]["code"], "E_OUTPUT");
    }
    let mut config = rava_reference::Config::default();
    config.runtime.bits = 4;
    let error = rava_reference::execute(&program, config).unwrap_err();
    let reference = error.diagnostic(&program);
    assert_eq!(reference.code, "E_RUNTIME");
    assert_eq!(reference.explanation.unwrap().reason.id(), "runtime.limit");
    assert_eq!(
        reference.message.as_ref(),
        diagnostic["message"].as_str().unwrap()
    );
    assert_eq!(
        reference.labels[0].span.range().start,
        diagnostic["labels"][0]["start"].as_u64().unwrap() as usize
    );
}
