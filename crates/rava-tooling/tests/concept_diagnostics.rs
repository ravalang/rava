use rava_diagnostics::Sources;
use rava_source::{SourceLimit, SourceStore, diagnostic::FactValue};

#[test]
fn comparison_diagnostic_families_share_original_frames_and_optional_emphasis() {
    let declarations = [
        (
            "  supports order using function\n",
            "def key(from value of Day) ret Int =\n  return value.ordinal\n",
            "E_PARSE",
        ),
        (
            "  supports order using function missing key\n",
            "def key(from value of Day) ret Int =\n  return value.ordinal\n",
            "E_SCOPE",
        ),
        (
            "  supports order using function key\n",
            "def key(from value of Int) ret Int =\n  return value\n",
            "E_TYPE",
        ),
        (
            "  supports order using function key\n",
            "def key(from value of Day) ret Int requires [State] =\n  return value.ordinal\n",
            "E_EFFECT",
        ),
        (
            "  supports equality using function key\n",
            "def key(from value of Day) ret Day =\n  return value\n",
            "E_TYPE",
        ),
    ];
    for (clause, function, code) in declarations {
        let text = format!("# café 🌱\nclosed type Day has\n  ordinal of Int\n{clause}{function}def main() ret Int =\n  return 7\n").replace('\n',"\r\n");
        let source = SourceStore::default()
            .add("concept.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let diagnostics = rava_compiler::compile(&source).unwrap_err();
        let diagnostic = diagnostics
            .iter()
            .find(|d| d.code == code)
            .unwrap_or_else(|| panic!("{code}: {diagnostics:?}"));
        for label in &diagnostic.labels {
            assert_eq!(label.span.file(), source.file());
            assert_eq!(label.span.revision(), source.revision());
            source.slice(label.span).unwrap();
        }
        let sources = Sources::new([source.as_ref()]);
        let plain = rava_diagnostics::human(diagnostic, &sources, false);
        let emphasized = rava_diagnostics::human(diagnostic, &sources, true);
        assert!(!plain.contains('\u{1b}'), "{plain}");
        assert!(emphasized.contains("\u{1b}[1m"), "{emphasized:?}");
        assert!(plain.contains("concept.rava · line"), "{plain}");
        let primary = diagnostic.labels.iter().find(|l| l.primary).unwrap();
        let line = source.position(primary.span.range().start).unwrap().line;
        assert!(
            plain
                .lines()
                .any(|s| s.trim_start().starts_with(&format!("{line} "))),
            "{plain}"
        );
        if function.contains("value of Int") {
            let evidence = diagnostic.explanation.as_ref().unwrap();
            assert!(
                evidence
                    .facts
                    .iter()
                    .any(|f| matches!(f.value, FactValue::ExpectedType { .. }))
            );
            assert!(
                evidence
                    .facts
                    .iter()
                    .any(|f| matches!(f.value, FactValue::ActualType(_)))
            );
        }
        if code == "E_EFFECT" {
            assert!(diagnostic.explanation.as_ref().unwrap().facts.iter().any(|f|matches!(&f.value,FactValue::Effects {required,available} if required == &["State"] && available.is_empty())));
        }
        if function.contains("ret Day") {
            assert!(
                diagnostic
                    .explanation
                    .as_ref()
                    .unwrap()
                    .facts
                    .iter()
                    .any(|f| matches!(&f.value,FactValue::Cycle {nodes,..} if !nodes.is_empty()))
            );
        }
    }
}
