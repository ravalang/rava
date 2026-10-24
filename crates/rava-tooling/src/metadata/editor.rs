//! Editor adaptation of the shared export, with local sources retained separately.
use crate::workspace::{Analysis, Fact, location};
use rava_compiler::{
    metadata::{self as producer, View},
    package::Package,
    standard::StandardContext,
};
use rava_source::{Diagnostic, SourceSnapshot};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Debug)]
pub(crate) enum Input {
    Package(Arc<Package>),
    Standalone {
        source: Arc<SourceSnapshot>,
        context: StandardContext,
    },
}
impl Input {
    pub(crate) fn checked(&self) -> Result<producer::CheckedMetadata, Vec<Diagnostic>> {
        match self {
            Self::Package(package) => producer::checked_package(package, View::Local),
            Self::Standalone { source, context } => {
                producer::checked_source(source.clone(), context, View::Local)
            }
        }
    }
}

/// Metadata diagnostics keep the existing machine facts and local UTF-16 mapper.
/// Compiler diagnostics retain their owning `rava` channel.
pub fn diagnostics(analysis: &Analysis, fallback: &str) -> BTreeMap<String, Vec<Value>> {
    let Err(diagnostics) = analysis.metadata() else {
        return BTreeMap::new();
    };
    let diagnostics = diagnostics
        .iter()
        .filter(|d| matches!(d.code, "E_METADATA" | "E_TEST"))
        .cloned()
        .collect::<Vec<_>>();
    let mut projected = Analysis {
        sources: analysis.sources.clone(),
        ..Analysis::default()
    };
    projected.add_diagnostics(&diagnostics, fallback);
    for values in projected.diagnostics.values_mut() {
        for value in values {
            value["source"] = "rava-metadata".into();
        }
    }
    projected.diagnostics
}

/// Join an existing checked semantic definition to the original declaration
/// span. Imported aliases therefore share one author block without name parsing.
pub fn hover_documentation(analysis: &Analysis, fact: &Fact) -> Option<String> {
    let export = analysis.metadata().ok()?;
    let at = fact.definition.as_ref().unwrap_or(&fact.location);
    let original = analysis.sources.get(&at.uri)?;
    let original_id = (original.file(), original.revision());
    let symbol = export.document()["symbols"]
        .as_array()?
        .iter()
        .filter_map(|symbol| {
            let span = export
                .sources
                .resolve_at(&symbol["declaration"], original_id)?;
            let declaration = location(original, span)?;
            (declaration.uri == at.uri
                && declaration.bytes.start <= at.bytes.start
                && declaration.bytes.end >= at.bytes.end)
                .then_some((declaration.bytes.len(), symbol))
        })
        .min_by_key(|(len, _)| *len)?
        .1;
    let mut result = String::new();
    if let Some(prose) = symbol["documentation"]["markdown"].as_str() {
        result.push_str(prose);
    }
    if let Some(operation) = export.document()["operations"]
        .as_array()?
        .iter()
        .find(|op| op["symbol"]["key"] == symbol["key"])
    {
        for section in super::SECTIONS {
            let value = &operation["sections"][section];
            let text = value["text"].as_str().or_else(|| value["reason"].as_str());
            if let Some(text) = text {
                if !result.is_empty() {
                    result.push('\n');
                }
                result.push_str(section);
                result.push_str(": ");
                result.push_str(text);
            }
        }
    }
    if result.is_empty() {
        None
    } else {
        Some(safe_plaintext(&result))
    }
}

/// What a writer needs from a library function's documentation in hover: its
/// summary, when it fails, and its first example. The engineering sections stay in the file.
pub struct WriterDocumentation {
    pub summary: Option<String>,
    pub failure: Option<String>,
    pub example: Option<String>,
}
pub fn hover_writer(analysis: &Analysis, fact: &Fact) -> Option<WriterDocumentation> {
    let export = analysis.metadata().ok()?;
    let at = fact.definition.as_ref().unwrap_or(&fact.location);
    let original = analysis.sources.get(&at.uri)?;
    let original_id = (original.file(), original.revision());
    let symbol = export.document()["symbols"]
        .as_array()?
        .iter()
        .filter_map(|symbol| {
            let span = export
                .sources
                .resolve_at(&symbol["declaration"], original_id)?;
            let declaration = location(original, span)?;
            (declaration.uri == at.uri
                && declaration.bytes.start <= at.bytes.start
                && declaration.bytes.end >= at.bytes.end)
                .then_some((declaration.bytes.len(), symbol))
        })
        .min_by_key(|(len, _)| *len)?
        .1;
    let summary = symbol["documentation"]["markdown"]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(safe_plaintext);
    let failure = export.document()["operations"]
        .as_array()
        .and_then(|operations| {
            operations
                .iter()
                .find(|op| op["symbol"]["key"] == symbol["key"])
        })
        .and_then(|operation| operation["sections"]["failure"]["text"].as_str())
        .filter(|text| !text.starts_with("There is no declared Outcome"))
        .map(safe_plaintext);
    let example = export.document()["examples"]
        .as_array()
        .and_then(|examples| {
            examples.iter().find(|example| {
                example["owner"] == symbol["key"] || example["owner"]["key"] == symbol["key"]
            })
        })
        .and_then(|example| example["text"].as_str())
        .map(|text| text.trim_end().to_owned());
    Some(WriterDocumentation {
        summary,
        failure,
        example,
    })
}

/// Guarantees are joined through checked declaration spans and exact named forms.
/// Public wording contains neither the representation nor a selected key name.
pub fn hover_contract(analysis: &Analysis, fact: &Fact) -> Option<String> {
    use producer::{Construction, Eligibility, Property, Representation};
    let checked = analysis.checked_metadata().ok()?;
    let at = fact.definition.as_ref().unwrap_or(&fact.location);
    let source = analysis.sources.get(&at.uri)?;
    let representative = analysis.representative_span(at)?;
    let declaration = checked
        .declarations
        .iter()
        .filter_map(|row| {
            let span = row.declaration?;
            (span.file() == representative.file()
                && span.revision() == representative.revision()
                && span.range().start <= representative.range().start
                && span.range().end >= representative.range().end)
                .then_some((span.range().len(), row))
        })
        .min_by_key(|(length, _)| *length)
        .map(|(_, row)| row);
    let value_contract;
    let contract = if matches!(fact.role(), "local" | "binding" | "parameter" | "constant") {
        let binding = source.span(at.bytes.clone()).ok()?;
        let access = analysis
            .sources
            .get(&fact.location.uri)?
            .span(fact.location.bytes.clone())
            .ok()?;
        value_contract = analysis.receiver_context(&fact.location.uri)?.contract(
            binding,
            access,
            &checked.named_contracts,
        )?;
        &value_contract
    } else {
        checked.named_contracts.get(&declaration?.ty)?
    };
    if contract.representation == Representation::Builtin {
        return None;
    }
    let mut lines = Vec::new();
    if contract.representation == Representation::Closed {
        lines.push("Closed type.".to_string());
    }
    lines.push(
        match contract.construction {
            Construction::Public => "Can be constructed from its public representation.",
            Construction::Owner => "Construction belongs to its defining module.",
            Construction::Runtime => "Created by its provided operations.",
        }
        .to_string(),
    );
    match (&contract.comparison.equality, &contract.comparison.order) {
        (Eligibility::Yes, Eligibility::Yes) => lines.push("Supports equality and order.".into()),
        (Eligibility::Yes, Eligibility::No) => {
            lines.push("Supports equality; order is unavailable.".into())
        }
        (Eligibility::No, Eligibility::No) => {
            lines.push("Equality and order are unavailable.".into())
        }
        _ => {
            for (name, eligibility) in [
                ("Equality", &contract.comparison.equality),
                ("Order", &contract.comparison.order),
            ] {
                lines.push(describe_eligibility(name, eligibility));
            }
        }
    }
    for (name, eligibility) in [
        ("Copying", &contract.safety.copyable),
        ("Comparison safety", &contract.safety.comparison_safe),
        ("Task transfer", &contract.safety.transferable),
    ] {
        if !matches!(eligibility, Eligibility::Yes) {
            lines.push(describe_eligibility(name, eligibility));
        }
    }
    fn describe_eligibility(name: &str, eligibility: &Eligibility) -> String {
        match eligibility {
            Eligibility::Yes => format!("{name} is supported."),
            Eligibility::No => format!("{name} is unavailable."),
            Eligibility::Dependent {
                arguments,
                value_dependent,
            } => {
                let mut requirements = arguments
                    .iter()
                    .map(|argument| {
                        format!(
                            "type argument {} {}",
                            argument.ordinal + 1,
                            match argument.property {
                                Property::Equality => "supports equality",
                                Property::Order => "supports order",
                                Property::Copyable => "can be copied",
                                Property::ComparisonSafe => "is safe for comparison",
                                Property::Transferable => "can be transferred to a task",
                            }
                        )
                    })
                    .collect::<Vec<_>>();
                if *value_dependent {
                    requirements.push("the actual captured values can be transferred".into());
                }
                format!("{name} requires {}.", requirements.join(" and "))
            }
        }
    }
    Some(lines.join("\n"))
}
fn safe_plaintext(text: &str) -> String {
    let mut result = String::new();
    let mut characters = text.chars().peekable();
    while let Some(ch) = characters.next() {
        match ch {
            '\r' if characters.peek() == Some(&'\n') => {}
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '&' => result.push_str("&amp;"),
            '\n' | '\t' => result.push(ch),
            ch if ch.is_control() => result.extend(ch.escape_default()),
            ch => result.push(ch),
        }
    }
    result
}

#[cfg(test)]
mod physical_hover_tests {
    use super::*;
    use crate::workspace::{ToolingWorkspace, uri_from_path};
    use rava_source::{SourceLimit, SourceStore};

    #[test]
    fn hover_normalizes_crlf_and_keeps_control_characters_visible() {
        assert_eq!(
            safe_plaintext("Café\r\nnext\rlast\u{1b}<tag>"),
            "Café\nnext\\rlast\\u{1b}&lt;tag&gt;"
        );
    }

    #[test]
    fn documentation_joins_the_selected_equivalent_source_revision() {
        let root = std::env::temp_dir();
        let uri = uri_from_path(&root.join("rava-hover-original.rava")).unwrap();
        let copy = root.join("rava-hover-copy.rava");
        let copy_uri = uri_from_path(&copy).unwrap();
        let text = "## @rava 1\r\n## Café documentation.\r\npublic def answer() ret Int =\r\n  return 42\r\ndef main() ret Int =\r\n  return call answer()\r\n";
        let mut workspace =
            ToolingWorkspace::with_standard_context(StandardContext::from_root("/unused-standard"));
        workspace.open(&uri, 1, text).unwrap();
        let analyzed = workspace.analyze(&uri).unwrap();
        assert!(analyzed.successful);
        let export = analyzed.metadata().unwrap();
        let source_key = export
            .sources
            .physical_sources()
            .find(|row| {
                row.snapshot.name() == root.join("rava-hover-original.rava").to_str().unwrap()
            })
            .unwrap()
            .key
            .clone();
        let mut store = SourceStore::default();
        let copied = store
            .add(
                copy.to_str().unwrap(),
                text.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let mut analysis = (*analyzed).clone();
        analysis
            .metadata_cache
            .get_mut()
            .unwrap()
            .as_mut()
            .unwrap()
            .sources
            .bind_equivalent(&source_key, copied.clone())
            .unwrap();
        analysis.sources.insert(copy_uri.clone(), copied.clone());
        let mut fact = (**analysis
            .facts
            .iter()
            .find(|fact| fact.kind == "call")
            .unwrap())
        .clone();
        fact.location.uri = copy_uri.clone();
        fact.definition.as_mut().unwrap().uri = copy_uri.clone();
        assert_eq!(
            hover_documentation(&analysis, &fact).as_deref(),
            Some("Café documentation.\n")
        );
        // Equal bytes in a newer snapshot still require that original revision
        // to be admitted explicitly before it can select the portable anchor.
        let newer = store
            .revise(copied.file(), text.as_bytes(), SourceLimit::default())
            .unwrap();
        analysis.sources.insert(copy_uri, newer);
        assert_eq!(hover_documentation(&analysis, &fact), None);
    }
}
