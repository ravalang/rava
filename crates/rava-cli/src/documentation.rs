//! Public documentation consumes the same checked metadata as editor and tests.
use rava_compiler::metadata::{CheckedMetadata, View};
use rava_source::identity::SymbolKey;
use rava_source::{
    Diagnostic,
    diagnostic::{Explanation, FactValue, Reason},
};
use rava_tooling::metadata::{
    MAX_EXPORT_BYTES, SECTIONS,
    export::{self, ExampleChecker, Export},
};
use serde_json::Value;
use std::collections::BTreeMap;

/// The caller captures/checks its package once and supplies its immutable public
/// example checker. This command performs no execution or filesystem writes.
pub(crate) fn execute(
    checked: &CheckedMetadata,
    checker: &mut dyn ExampleChecker,
    json: bool,
) -> Result<Vec<u8>, Vec<Diagnostic>> {
    let export = export::assemble(checked, View::Public)?;
    execute_export(checked, &export, checker, json)
}
pub(crate) fn execute_export(
    checked: &CheckedMetadata,
    export: &Export,
    checker: &mut dyn ExampleChecker,
    json: bool,
) -> Result<Vec<u8>, Vec<Diagnostic>> {
    let diagnostics = export
        .check_examples(checker)
        .into_iter()
        .flat_map(|r| r.diagnostics)
        .collect::<Vec<_>>();
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    if json {
        return Ok(export.canonical_bytes().to_vec());
    }
    reference(export).map_err(|error| vec![reference_failure(checked, error)])
}

#[derive(Clone, Copy, Debug)]
enum ReferenceError {
    Limit {
        resource: &'static str,
        maximum: usize,
        observed: Option<usize>,
    },
    Allocation,
    Shape,
}
fn reference_failure(checked: &CheckedMetadata, error: ReferenceError) -> Diagnostic {
    if matches!(error, ReferenceError::Allocation) {
        return rava_runtime::RuntimeError::allocation("terminal reference bytes", None)
            .diagnostic("E_LIMIT", "render documentation");
    }
    let (code, reason, message) = match error {
        ReferenceError::Limit { .. } => (
            "E_LIMIT",
            Reason::MetadataLimit,
            "The terminal reference exceeds its output limit.",
        ),
        _ => (
            "E_METADATA",
            Reason::MetadataReference,
            "The checked documentation contains an unsupported type or row.",
        ),
    };
    let source = checked.sources.first().map(|s| s.snapshot.as_ref());
    let span = source.and_then(|s| s.span(0..0).ok());
    let mut explanation = Explanation::new(reason);
    explanation.fact(
        FactValue::Source {
            name: source.map_or("checked documentation", |s| s.name()).into(),
            byte_offset: span.map(|s| s.range().start),
            byte_length: span.map(|s| s.range().len()),
        },
        span,
    );
    match error {
        ReferenceError::Limit {
            resource,
            maximum,
            observed,
        } => {
            explanation.fact(
                FactValue::Budget {
                    name: resource.into(),
                    maximum: Some(maximum as u64),
                    observed: observed.map(|n| n as u64),
                },
                span,
            );
        }
        _ => {
            explanation.fact(
                FactValue::Requirement {
                    rule: "Design 59".into(),
                    detail: message.into(),
                },
                span,
            );
        }
    }
    match span {
        Some(span) => Diagnostic::at(code, "Design 59", message, span),
        None => Diagnostic::error(code, message),
    }
    .explained(explanation)
}
struct Writer {
    text: String,
    maximum: usize,
}
impl Writer {
    fn push(&mut self, text: &str) -> Result<(), ReferenceError> {
        let observed = self.text.len().checked_add(text.len());
        if observed.is_none_or(|n| n > self.maximum) {
            return Err(ReferenceError::Limit {
                resource: "terminal reference bytes",
                maximum: self.maximum,
                observed,
            });
        }
        self.text
            .try_reserve(text.len())
            .map_err(|_| ReferenceError::Allocation)?;
        self.text.push_str(text);
        Ok(())
    }
    fn prose(&mut self, text: &str) -> Result<(), ReferenceError> {
        for c in text.chars() {
            match c {
                '<' => self.push("&lt;")?,
                '>' => self.push("&gt;")?,
                '&' => self.push("&amp;")?,
                '\n' | '\t' => self.push(c.encode_utf8(&mut [0; 4]))?,
                c if c.is_control() => self.push(&format!("\\u{{{:x}}}", c as u32))?,
                c => self.push(c.encode_utf8(&mut [0; 4]))?,
            }
        }
        Ok(())
    }
    fn ty(&mut self, document: &Value, id: &Value, depth: usize) -> Result<(), ReferenceError> {
        if depth > 128 {
            return Err(ReferenceError::Limit {
                resource: "terminal type nesting",
                maximum: 128,
                observed: Some(depth),
            });
        }
        let form = &document["types"][id.as_u64().ok_or(ReferenceError::Shape)? as usize]["form"];
        match form["kind"].as_str().ok_or(ReferenceError::Shape)? {
            "named" => {
                let key = &form["declaration"];
                let module = &key["module"];
                if let Some(domain) = module["domain"].as_str() {
                    self.prose(domain)?;
                    self.push(".")?;
                }
                self.prose(
                    &key["name"]
                        .as_array()
                        .ok_or(ReferenceError::Shape)?
                        .iter()
                        .map(|v| v.as_str().ok_or(ReferenceError::Shape))
                        .collect::<Result<Vec<_>, _>>()?
                        .join("."),
                )?;
                let args = form["arguments"].as_array().ok_or(ReferenceError::Shape)?;
                if !args.is_empty() {
                    self.push(" of (")?;
                    for (i, arg) in args.iter().enumerate() {
                        if i > 0 {
                            self.push(", ")?;
                        }
                        self.ty(document, arg, depth + 1)?;
                    }
                    self.push(")")?;
                }
            }
            "parameter" => {
                self.push("T")?;
                self.push(
                    &form["ordinal"]
                        .as_u64()
                        .ok_or(ReferenceError::Shape)?
                        .to_string(),
                )?;
            }
            "function" => {
                self.push("Function(")?;
                for (i, p) in form["parameters"]
                    .as_array()
                    .ok_or(ReferenceError::Shape)?
                    .iter()
                    .enumerate()
                {
                    if i > 0 {
                        self.push(", ")?;
                    }
                    self.prose(p["label"].as_str().ok_or(ReferenceError::Shape)?)?;
                    self.push(" of ")?;
                    self.ty(document, &p["type"], depth + 1)?;
                }
                self.push(") ret ")?;
                self.ty(document, &form["result"], depth + 1)?;
                self.effects(&form["effects"])?;
            }
            "validated" => {
                self.push("Validated(")?;
                self.ty(document, &form["value"], depth + 1)?;
                self.push(", ")?;
                self.prose(
                    &form["rule"]["name"]
                        .as_array()
                        .ok_or(ReferenceError::Shape)?
                        .iter()
                        .map(|v| v.as_str().ok_or(ReferenceError::Shape))
                        .collect::<Result<Vec<_>, _>>()?
                        .join("."),
                )?;
                self.push(")")?;
            }
            _ => return Err(ReferenceError::Shape),
        }
        Ok(())
    }
    fn effects(&mut self, effects: &Value) -> Result<(), ReferenceError> {
        let values = effects.as_array().ok_or(ReferenceError::Shape)?;
        if !values.is_empty() {
            self.push(" requires [")?;
            for (i, e) in values.iter().enumerate() {
                if i > 0 {
                    self.push(", ")?;
                }
                self.prose(e.as_str().ok_or(ReferenceError::Shape)?)?;
            }
            self.push("]")?;
        }
        Ok(())
    }
}
fn reference(export: &Export) -> Result<Vec<u8>, ReferenceError> {
    let d = export.document();
    let key = |v: &Value| {
        serde_json::from_value::<SymbolKey>(v.clone()).map_err(|_| ReferenceError::Shape)
    };
    let operations = d["operations"]
        .as_array()
        .ok_or(ReferenceError::Shape)?
        .iter()
        .map(|o| Ok((key(&o["symbol"]["key"])?, o)))
        .collect::<Result<BTreeMap<_, _>, ReferenceError>>()?;
    let mut examples = BTreeMap::<SymbolKey, Vec<&Value>>::new();
    for example in d["examples"].as_array().ok_or(ReferenceError::Shape)? {
        examples
            .entry(key(&example["owner"]["key"])?)
            .or_default()
            .push(example);
    }
    let mut out = Writer {
        text: String::new(),
        maximum: MAX_EXPORT_BYTES,
    };
    out.push("Rava reference\nSnapshot ")?;
    out.push(export.snapshot())?;
    out.push("\n\n")?;
    for symbol in d["symbols"].as_array().ok_or(ReferenceError::Shape)? {
        if ["field", "case"].contains(
            &symbol["key"]["kind"]
                .as_str()
                .ok_or(ReferenceError::Shape)?,
        ) {
            continue;
        }
        let key = &symbol["key"];
        if let Some(domain) = key["module"]["domain"].as_str() {
            out.prose(domain)?;
            out.push(".")?;
        }
        out.prose(
            &key["name"]
                .as_array()
                .ok_or(ReferenceError::Shape)?
                .iter()
                .map(|v| v.as_str().ok_or(ReferenceError::Shape))
                .collect::<Result<Vec<_>, _>>()?
                .join("."),
        )?;
        out.push(" : ")?;
        out.ty(d, &symbol["type"], 0)?;
        out.push("\n")?;
        if symbol["availability"] == "unavailable" {
            out.push("Unavailable: ")?;
            out.prose(
                symbol["availability_reason"]
                    .as_str()
                    .ok_or(ReferenceError::Shape)?,
            )?;
            out.push("\n")?;
        }
        if let Some(prose) = symbol["documentation"]["markdown"].as_str() {
            out.prose(prose)?;
            out.push("\n")?;
        }
        let owner =
            serde_json::from_value::<SymbolKey>(key.clone()).map_err(|_| ReferenceError::Shape)?;
        if let Some(operation) = operations.get(&owner) {
            out.push("Documentation: ")?;
            out.push(
                operation["completeness"]
                    .as_str()
                    .ok_or(ReferenceError::Shape)?,
            )?;
            out.push("\n")?;
            for name in SECTIONS {
                let section = &operation["sections"][name];
                if section["state"] == "missing" {
                    continue;
                }
                out.push(name)?;
                out.push(": ")?;
                out.prose(
                    section[if section["state"] == "inapplicable" {
                        "reason"
                    } else {
                        "text"
                    }]
                    .as_str()
                    .ok_or(ReferenceError::Shape)?,
                )?;
                out.push("\n")?;
            }
        }
        for example in examples.get(&owner).into_iter().flatten() {
            out.push("Example ")?;
            out.prose(example["id"].as_str().ok_or(ReferenceError::Shape)?)?;
            out.push(" (")?;
            out.push(example["mode"].as_str().ok_or(ReferenceError::Shape)?)?;
            out.push(")\n")?;
            out.prose(example["text"].as_str().ok_or(ReferenceError::Shape)?)?;
            out.push("\n")?;
        }
        out.push("\n")?;
    }
    Ok(out.text.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_reference_failure_retains_measured_budget_and_source_evidence() {
        let mut store = rava_source::SourceStore::default();
        store
            .add("other.rava", b"", rava_source::SourceLimit::default())
            .unwrap();
        let source = store
            .add(
                "docs.rava",
                b"public def answer() ret Int =\n  return 42\n",
                rava_source::SourceLimit::default(),
            )
            .unwrap();
        let checked = rava_compiler::metadata::checked_source(
            source.clone(),
            &rava_compiler::standard::StandardContext::from_root("unused-standard-root"),
            View::Public,
        )
        .unwrap();
        let mut writer = Writer {
            text: String::new(),
            maximum: 4,
        };
        writer.prose("<").unwrap();
        assert_eq!(writer.text, "&lt;");
        let diagnostic = reference_failure(&checked, writer.push("a").unwrap_err());
        assert_eq!(writer.text, "&lt;");
        assert_eq!(diagnostic.code, "E_LIMIT");
        source.slice(diagnostic.labels[0].span).unwrap();
        let explanation = diagnostic.explanation.unwrap();
        explanation.validate().unwrap();
        assert_eq!(explanation.reason, Reason::MetadataLimit);
        assert!(explanation.facts.iter().any(|fact| matches!(
            &fact.value,
            FactValue::Budget {
                maximum: Some(4),
                observed: Some(5),
                ..
            }
        )));
        let depth = writer
            .ty(&serde_json::Value::Null, &serde_json::Value::Null, 129)
            .unwrap_err();
        let depth = reference_failure(&checked, depth).explanation.unwrap();
        depth.validate().unwrap();
        assert_eq!(depth.reason, Reason::MetadataLimit);
        assert!(depth.facts.iter().any(|fact| matches!(
            &fact.value,
            FactValue::Budget {
                maximum: Some(128),
                observed: Some(129),
                ..
            }
        )));
        for error in [ReferenceError::Shape, ReferenceError::Allocation] {
            let diagnostic = reference_failure(&checked, error);
            let explanation = diagnostic.explanation.unwrap();
            explanation.validate().unwrap();
            assert_eq!(
                explanation.reason,
                if matches!(error, ReferenceError::Shape) {
                    Reason::MetadataReference
                } else {
                    Reason::RuntimeAllocation
                }
            );
        }
    }
    #[test]
    fn opaque_named_types_render_their_checked_nominal_name() {
        let document = serde_json::json!({"types":[{"id":0,"form":{
            "kind":"named","declaration":{"module":{"origin":"standard","domain":"Rava.Arguments","bundle_digest":"a".repeat(64)},
            "kind":"alias","name":["Arguments"]},"arguments":[],"opaque":true}}]});
        let mut writer = Writer {
            text: String::new(),
            maximum: MAX_EXPORT_BYTES,
        };
        writer.ty(&document, &serde_json::json!(0), 0).unwrap();
        assert_eq!(writer.text, "Rava.Arguments.Arguments");
    }
}
