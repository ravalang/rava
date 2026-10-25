//! Summary controls keep ordinary module admission, effects and typed calls.
use rava_compiler::{package::Package, standard::StandardContext};
use rava_source::SourceStore;
use std::{
    fs,
    sync::atomic::{AtomicU64, Ordering},
};

fn compile(body: &str) -> Result<rava_core::VerifiedProgram, Vec<rava_source::Diagnostic>> {
    compile_profile(body, rava_core::LanguageProfile::CURRENT)
}

fn compile_profile(
    body: &str,
    profile: rava_core::LanguageProfile,
) -> Result<rava_core::VerifiedProgram, Vec<rava_source::Diagnostic>> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "rava-summary-interface-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    rava_stdlib::write_payload(&root).unwrap();
    let source = SourceStore::default()
        .add("summary.rava", body.as_bytes(), Default::default())
        .unwrap();
    let context = StandardContext::from_root(&root).with_profile(profile);
    let result = Package::standalone_with_context(source, &context)
        .map_err(|error| error.diagnostics)
        .and_then(|p| p.compile(None));
    fs::remove_dir_all(root).unwrap();
    result
}

const SOURCE: &str = "import Rava.Summary as Summaries\ndef summarize(using provider of TextProvider) ret Outcome of Summary because TextServiceIssue requires [Network] =\n  return call Summaries.summarize(from: text\"Notes\", using: provider)\ndef main() ret Bool =\n  return true\n";

#[test]
fn summary_module_retains_primitive_availability_in_every_language_profile() {
    for profile in [
        rava_core::LanguageProfile::V0_1,
        rava_core::LanguageProfile::V0_2,
        rava_core::LanguageProfile::CURRENT,
    ] {
        compile_profile(SOURCE, profile).unwrap();
    }
}

#[test]
fn omitted_controls_and_explicit_overrides_compile_with_the_same_result_contract() {
    for controls in [
        "",
        ", style: SummaryStyle.Detailed",
        ", length: SummaryLength.Automatic",
        ", length: SummaryLength.Words with 300, focus: \"Owners\"",
    ] {
        let source = SOURCE.replace(
            "from: text\"Notes\", using: provider)",
            &format!("from: text\"Notes\", using: provider{controls})"),
        );
        compile(&source).unwrap_or_else(|e| panic!("{source}\n{e:?}"));
    }
}

#[test]
fn summary_controls_are_typed_and_cannot_hide_the_network_effect() {
    for (controls, label, ty) in [
        (", style: true", "style", "SummaryStyle"),
        (", length: 120", "length", "SummaryLength"),
        (", focus: text\"Owners\"", "focus", "String"),
    ] {
        let source = SOURCE.replace(
            "from: text\"Notes\", using: provider)",
            &format!("from: text\"Notes\", using: provider{controls})"),
        );
        let errors = compile(&source).unwrap_err();
        assert!(errors.iter().any(|d| d.code == "E_TYPE"), "{errors:?}");
        assert!(
            errors
                .iter()
                .any(|d| d.message.contains(&format!("`{label}:`")) && d.message.contains(ty)),
            "{errors:?}"
        );
    }
    let errors = compile(&SOURCE.replace("requires [Network]", "")).unwrap_err();
    assert!(errors.iter().any(|d| d.code == "E_EFFECT"), "{errors:?}");
    assert!(
        errors.iter().any(|d| d.message.contains("Network")),
        "{errors:?}"
    );
}

#[test]
fn summary_missing_arguments_do_not_require_defaulted_controls() {
    let errors =
        compile(&SOURCE.replace("from: text\"Notes\", using: provider", "using: provider"))
            .unwrap_err();
    let error = errors.iter().find(|d| d.code == "E_LABEL").unwrap();
    assert_eq!(error.message.as_ref(), "This call still needs `from:`.");
    let proposals = &error.explanation.as_ref().unwrap().proposals;
    assert!(proposals.iter().any(|p| p.preview.contains("from:")));
    assert!(!proposals.iter().any(|p| {
        ["style:", "length:", "focus:"]
            .iter()
            .any(|label| p.preview.contains(label))
    }));
}

#[test]
fn summary_private_bridge_cannot_be_called_by_project_code() {
    for name in [
        "_rava_summary_summarize",
        "Summaries._rava_summary_summarize",
        "Core._rava_summary_summarize",
    ] {
        let errors = compile(&SOURCE.replace("Summaries.summarize", name)).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|d| matches!(d.code, "E_SCOPE" | "E_IMPORT")),
            "{errors:?}"
        );
    }
}

#[test]
fn summary_bridge_rejects_forged_arguments_and_results() {
    let program = compile(SOURCE).unwrap();
    let mut covered = false;
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            else {
                continue;
            };
            if *operation as u32 != 471 {
                continue;
            }
            covered = true;
            let kinds: Vec<_> = arguments
                .iter()
                .map(|a| function.registers[a.0].ty.native_kind())
                .collect();
            let out = function.registers[instruction.destination.0]
                .ty
                .native_kind();
            let validate = |args: &[u32], result| {
                rava_core::summaries::validate_operation(&program, 471, args, result)
            };
            validate(&kinds, out).unwrap();
            assert!(validate(&kinds[..4], out).is_err());
            let mut extra = kinds.clone();
            extra.push(rava_core::Type::Bool.native_kind());
            assert!(validate(&extra, out).is_err());
            for index in 0..kinds.len() {
                let mut wrong = kinds.clone();
                wrong[index] = rava_core::Type::Bool.native_kind();
                assert!(validate(&wrong, out).is_err(), "argument {index}");
            }
            assert!(validate(&kinds, rava_core::Type::Unit.native_kind()).is_err());
            assert_eq!(operation.diagnostic_name(), "summarize");
        }
    }
    assert!(covered);
}
