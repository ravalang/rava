//! Test receipts use the common diagnostic model and terminal renderer.
use super::*;
use serde_json::Value;
use std::sync::Arc;

// Closed names accepted by this paired compiler/runtime build. Unknown names
// remain protocol errors; the process boundary never interns arbitrary strings.
const CODES: &[&str] = &[
    "E_AMBIGUOUS_CONSTRUCTOR",
    "E_CONFIG",
    "E_CORE",
    "E_EFFECT",
    "E_ENCODING",
    "E_ENTRY",
    "E_EXECUTE",
    "E_EXHAUSTIVE",
    "E_EXIT_TARGET",
    "E_FORMAT",
    "E_GRANT",
    "E_HOST_RUNTIME",
    "E_IMPORT",
    "E_INIT",
    "E_INIT_CYCLE",
    "E_IO",
    "E_LABEL",
    "E_LAUNCH",
    "E_LIMIT",
    "E_LOCK",
    "E_LOCK_CONFLICT",
    "E_LOCK_MISSING",
    "E_LOCK_STALE",
    "E_LSP_REQUEST",
    "E_LSP_TRANSPORT",
    "E_MANIFEST",
    "E_METADATA",
    "E_MISSING_RETURN",
    "E_MODULE_CYCLE",
    "E_MODULE_DOMAIN",
    "E_MODULE_PATH",
    "E_OTHER",
    "E_OUTPUT",
    "E_PARSE",
    "E_PRIVATE",
    "E_QUERY_TERMINAL",
    "E_RANGE",
    "E_RESOURCE",
    "E_RUNTIME",
    "E_SCOPE",
    "E_STANDARD_LIBRARY",
    "E_SUBJECT",
    "E_TASK_OWNER",
    "E_TEST",
    "E_TOOLCHAIN",
    "E_TYPE",
    "E_UNAVAILABLE",
    "E_UNCONSUMED_RESULT",
    "E_UNDETERMINED_TYPE",
    "E_UNREACHABLE",
    "E_UNSUPPORTED_FEATURE",
    "E_USAGE",
    "E_VOCABULARY",
    "E_WORKSPACE",
];
const RULES: &[&str] = &[
    "Design 59",
    "R001",
    "R002",
    "R003",
    "R007",
    "R008",
    "R009",
    "R010",
    "R012",
    "R013",
    "R014",
    "R015",
    "R016",
    "R017",
    "R018",
    "R020",
    "R021",
    "R022",
    "R023",
    "R027",
    "R031",
    "R032",
    "R033",
    "R034",
    "R036",
    "R037",
    "R039",
    "R040",
    "R041",
    "R043",
    "R044",
    "R045",
    "R047",
    "R048",
    "R050",
    "R052",
    "R053",
    "R058",
    "R059",
    "R060",
    "R062",
    "R065",
    "R066",
    "R068",
    "R069",
    "R070",
    "R071",
    "R072",
    "R073",
];

pub(super) fn restore_local(
    value: &Value,
    sources: &Sources<'_>,
) -> Result<Diagnostic, rava_diagnostics::wire::WireError> {
    let (code, rule) = static_names(value)?;
    rava_diagnostics::test_sources::restore_local(value, sources, code, rule)
}
/// Resolve only the paired compiler/runtime's registered static names.
pub(crate) fn static_names(
    value: &Value,
) -> Result<(&'static str, Option<&'static str>), rava_diagnostics::wire::WireError> {
    use rava_diagnostics::wire::WireError;
    let code = CODES
        .iter()
        .copied()
        .find(|code| Some(*code) == value["code"].as_str())
        .ok_or(WireError::Invalid("unregistered test diagnostic code"))?;
    let rule = if value["rule"].is_null() {
        None
    } else {
        Some(
            RULES
                .iter()
                .copied()
                .find(|rule| Some(*rule) == value["rule"].as_str())
                .ok_or(WireError::Invalid("unregistered test diagnostic rule"))?,
        )
    };
    Ok((code, rule))
}
fn name(value: &Value) -> String {
    let symbol = if value.get("owner").is_some() {
        &value["owner"]
    } else {
        value
    };
    let parsed = serde_json::from_value::<rava_source::identity::SymbolKey>(symbol["key"].clone());
    let mut name = parsed
        .map(|key| testing_worker::selected_name(&key))
        .unwrap_or_else(|_| "selected test".into());
    if let Some(example) = value["example"].as_str() {
        name.push_str(" / ");
        name.push_str(example);
    }
    name
}
pub(super) fn human(
    report: &Value,
    sources: &[Arc<SourceSnapshot>],
    color: Color,
) -> io::Result<()> {
    let sources = Sources::new(sources.iter().map(Arc::as_ref));
    let mut output = io::stdout().lock();
    if report["mode"] == "list" {
        for test in report["discovered"].as_array().into_iter().flatten() {
            writeln!(output, "{}", name(&test["symbol"]))?;
        }
    }
    for receipt in report["receipts"].as_array().into_iter().flatten() {
        writeln!(
            output,
            "{} · {}",
            receipt["status"].as_str().unwrap_or("faulted"),
            name(&receipt["test"])
        )?;
    }
    writeln!(
        output,
        "Tests: {}.",
        report["status"].as_str().unwrap_or("invalid")
    )?;
    drop(output);
    let mut errors = io::stderr().lock();
    let mut diagnostics = report["diagnostics"]
        .as_array()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    for field in ["examples", "receipts"] {
        for row in report[field].as_array().into_iter().flatten() {
            diagnostics.extend(row["diagnostics"].as_array().into_iter().flatten());
        }
    }
    for value in diagnostics {
        let diagnostic =
            restore_local(value, &sources).map_err(|e| io::Error::other(format!("{e:?}")))?;
        writeln!(
            errors,
            "{}",
            rava_diagnostics::human(&diagnostic, &sources, color.stderr())
        )?;
    }
    Ok(())
}
