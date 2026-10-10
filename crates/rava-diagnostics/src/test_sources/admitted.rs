//! Construct one Diagnostic directly from admitted portable values and originals.
use super::*;
use crate::{
    wire::{AdmittedValueRef, AdmittedWireError},
    wire_decode::{
        schema,
        typed::{Budget, WORKSPACE as TYPE_WORKSPACE},
    },
};
use rava_source::evidence::{MAX_EDGES, MAX_FACTS};
use std::mem::size_of;
mod projection;

#[derive(Debug)]
pub struct AdmittedDiagnostic {
    diagnostic: Diagnostic,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
impl AdmittedDiagnostic {
    pub fn diagnostic(&self) -> &Diagnostic {
        &self.diagnostic
    }
    /// Additional owned storage; excludes wire, SourceMap and checked evidence.
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}
impl SourceMap {
    pub fn restore_admitted_at(
        &self,
        portable: AdmittedValueRef<'_>,
        code: &'static str,
        rule: Option<&'static str>,
        selection: &[SourceSelection<'_>],
        remaining_metadata: usize,
    ) -> Result<AdmittedDiagnostic, AdmittedWireError> {
        restore(
            self,
            None,
            portable,
            code,
            rule,
            selection,
            remaining_metadata,
        )
    }
}
impl EvidenceSources<'_> {
    pub fn restore_admitted_at(
        &self,
        portable: AdmittedValueRef<'_>,
        code: &'static str,
        rule: Option<&'static str>,
        selection: &[SourceSelection<'_>],
        remaining_metadata: usize,
    ) -> Result<AdmittedDiagnostic, AdmittedWireError> {
        restore(
            self.sources,
            Some(self.context),
            portable,
            code,
            rule,
            selection,
            remaining_metadata,
        )
    }
}
struct Original<'a, 's> {
    map: &'a SourceMap,
    selection: &'a [SourceSelection<'s>],
}
impl Original<'_, '_> {
    fn span(&self, location: &Value) -> Result<Span, WireError> {
        let key = self.map.portable_key(location)?;
        self.map.coordinates(key, location, true)?;
        self.map
            .selected_source(key, self.selection)?
            .span(schema::index(&location["start"])?..schema::index(&location["end"])?)
            .map_err(|_| invalid("source range or UTF-8 boundary"))
    }
    fn revision(&self, value: &Value) -> Result<Span, WireError> {
        keys(value, &["source", "source_hash"])?;
        let key = self.map.portable_key(value)?;
        self.map
            .selected_source(key, self.selection)?
            .span(0..0)
            .map_err(|_| invalid("validation source"))
    }
    fn top(&self, value: &Value) -> Result<(), WireError> {
        let labels = schema::array(&value["labels"])?;
        let primary = labels
            .iter()
            .find(|l| l["primary"] == true)
            .or(labels.first());
        if let Some(primary) = primary {
            if value["source"].as_str() != Some(self.map.portable_key(primary)?) {
                return Err(invalid("top-level source identity"));
            }
        } else if !value["source"].is_null() {
            return Err(invalid("unanchored top-level source"));
        }
        Ok(())
    }
    fn local_size(&self, value: &Value) -> Result<(), WireError> {
        let mut size = encoded_size(value)? as i128;
        locations(value, |location| {
            let key = self.map.portable_key(location)?;
            let positions = self.map.coordinates(key, location, true)?;
            let source = self.map.selected_source(key, self.selection)?;
            replacing(&mut size, location, "source", &source.name())?;
            replacing(&mut size, location, "file_id", &source.file().number())?;
            replacing(&mut size, location, "revision", &source.revision().number())?;
            for (name, number) in [
                "line",
                "column",
                "utf16_column",
                "end_line",
                "end_column",
                "end_utf16_column",
            ]
            .into_iter()
            .zip(positions)
            {
                replacing(&mut size, location, name, &number)?;
            }
            Ok(())
        })?;
        #[derive(serde::Serialize)]
        struct LocalRevision {
            file_id: u64,
            revision: u64,
        }
        if !value["explanation"].is_null() {
            for proposal in schema::array(&value["explanation"]["proposals"])? {
                if !proposal["validation"].is_null() {
                    for revision in schema::array(&proposal["validation"]["source_revisions"])? {
                        let span = self.revision(revision)?;
                        size += encoded_size(&LocalRevision {
                            file_id: span.file().number(),
                            revision: span.revision().number(),
                        })? as i128
                            - encoded_size(revision)? as i128;
                    }
                }
            }
        }
        let labels = schema::array(&value["labels"])?;
        if let Some(primary) = labels
            .iter()
            .find(|l| l["primary"] == true)
            .or(labels.first())
        {
            let key = self.map.portable_key(primary)?;
            replacing(
                &mut size,
                value,
                "source",
                &self.map.selected_source(key, self.selection)?.name(),
            )?;
        }
        if size > wire::MAX_ENCODED_BYTES as i128 {
            return Err(WireError::Limit);
        }
        Ok(())
    }
}
fn locations(
    value: &Value,
    mut visit: impl FnMut(&Value) -> Result<(), WireError>,
) -> Result<(), WireError> {
    for label in schema::array(&value["labels"])? {
        visit(label)?;
    }
    if !value["explanation"].is_null() {
        let e = &value["explanation"];
        for fact in schema::array(&e["facts"])? {
            if !fact["origin"].is_null() {
                visit(&fact["origin"])?;
            }
        }
        for proposal in schema::array(&e["proposals"])? {
            for edit in schema::array(&proposal["edits"])? {
                visit(&edit["location"])?;
            }
        }
    }
    Ok(())
}
// The pinned serde_json count writer keeps one Compound and one borrowed
// container iterator per admitted nesting level (at most 128). Integer, float
// and escape formatting use fixed buffers; the writer itself is one usize.
// Sink has the same borrowed-writer layout as encoded_size's private Count.
type CountCompound = serde_json::ser::Compound<
    'static,
    &'static mut std::io::Sink,
    serde_json::ser::CompactFormatter,
>;
const COUNT_FRAME: usize = size_of::<CountCompound>()
    + size_of::<std::slice::Iter<'static, Value>>()
    + size_of::<serde_json::map::Iter<'static>>()
    + 12 * size_of::<usize>();
const COUNT_WORKSPACE: usize = 128 * COUNT_FRAME
    + size_of::<serde_json::Serializer<&'static mut std::io::Sink>>()
    + size_of::<usize>()
    + size_of::<[u8; 40]>()
    + size_of::<[u8; 24]>()
    + size_of::<[u8; 6]>()
    + 2 * size_of::<serde_json::Error>()
    + size_of::<std::io::Error>()
    + 4 * size_of::<usize>();
// Typed construction/identity checks and the borrowed count walk run in separate
// phases. Retaining both allowances also covers the outer partial builders.
const WORKSPACE: usize = TYPE_WORKSPACE
    + COUNT_WORKSPACE
    + size_of::<Original<'static, 'static>>()
    + size_of::<Diagnostic>()
    + size_of::<Explanation>()
    + size_of::<Proposal>()
    + size_of::<Fact>()
    + size_of::<Label>()
    + size_of::<SourceEdit>()
    + 8 * size_of::<std::slice::Iter<'static, Value>>()
    + 2 * size_of::<String>()
    + 4 * size_of::<Vec<Span>>()
    + 32 * size_of::<usize>();

fn restore(
    map: &SourceMap,
    context: Option<&dyn EvidenceIdentityContext>,
    portable: AdmittedValueRef<'_>,
    code: &'static str,
    rule: Option<&'static str>,
    selection: &[SourceSelection<'_>],
    remaining: usize,
) -> Result<AdmittedDiagnostic, AdmittedWireError> {
    let mut budget = Budget::for_diagnostic(remaining);
    budget.reserve(size_of::<AdmittedDiagnostic>())?;
    budget.reserve(WORKSPACE)?;
    let input = portable.value();
    map.check_selection(selection)?;
    let presentation = schema::diagnostic(input)?;
    if text(input, "code")? != code || input["rule"].as_str() != rule {
        return Err(invalid("static diagnostic name").into());
    }
    let reason = if input["explanation"].is_null() {
        None
    } else {
        let e = &input["explanation"];
        let reason = schema::explanation(e)?;
        for fact in schema::array(&e["facts"])? {
            schema::fact(fact)?;
        }
        schema::proposals(
            &e["proposals"],
            schema::array(&e["facts"])?.len(),
            schema::Revisions::Portable,
        )?;
        Some(reason)
    };
    let diagnostic = {
        let originals = Original { map, selection };
        originals.top(input)?;
        originals.local_size(input)?;
        let message: String = budget.field(input, "message")?;
        let message_capacity = message.capacity();
        budget.reserve(message.len())?;
        let message = message.into_boxed_str();
        budget.release(message_capacity);
        let notes = budget.field(input, "notes")?;
        budget.reserve(size_of::<PresentationClipping>())?;
        let clipping = &input["presentation_clipping"];
        let presentation_clipping = Box::new(PresentationClipping {
            message: budget.field(clipping, "message")?,
            notes: budget.field(clipping, "notes")?,
        });
        let mut labels = budget.vector(schema::array(&input["labels"])?.len())?;
        for label in schema::array(&input["labels"])? {
            labels.push(Label {
                span: originals.span(label)?,
                message: budget.field(label, "message")?,
                primary: budget.field(label, "primary")?,
            });
        }
        let explanation = if let Some(reason) = reason {
            budget.reserve(size_of::<Explanation>())?;
            Some(Box::new(explanation(
                &originals,
                context,
                &input["explanation"],
                reason,
                presentation,
                &mut budget,
            )?))
        } else {
            None
        };
        Diagnostic {
            severity: if text(input, "severity")? == "error" {
                Severity::Error
            } else {
                Severity::Warning
            },
            code,
            rule,
            message,
            labels,
            notes,
            explanation,
            presentation_clipping,
        }
    };
    budget.release(WORKSPACE);
    Ok(AdmittedDiagnostic {
        diagnostic,
        metadata_bytes: budget.used(),
        peak_metadata_bytes: budget.peak(),
    })
}

// Rust 1.96 Explanation::validate: parents outer Vec and each growing usize
// vector (the refusing fifth entry grows 4 -> 8), color Vec, and one DFS Vec.
// Each node enters once before either completion or cycle refusal, so pending
// entries never exceed n + e + 1. A growth may retain old + new buffers;
// 3 * the next power-of-two covers that overlap including Vec's min capacity 4.
// The final component covers cause_depth's fixed cache and at most MAX_FACTS
// recursive frames, each containing a borrowed edge iterator and scalar state.
fn graph_workspace(facts: usize, edges: usize) -> usize {
    size_of::<Vec<Vec<usize>>>()
        + facts * size_of::<Vec<usize>>()
        + facts * 8 * size_of::<usize>()
        + size_of::<Vec<u8>>()
        + facts
        + size_of::<Vec<(usize, bool)>>()
        + 3 * (facts + edges + 1).max(4).next_power_of_two() * size_of::<(usize, bool)>()
        + MAX_FACTS
            * (9 * size_of::<usize>() + size_of::<std::slice::Iter<'static, (usize, usize)>>())
}
fn explanation(
    originals: &Original<'_, '_>,
    context: Option<&dyn EvidenceIdentityContext>,
    input: &Value,
    reason: Reason,
    presentation: usize,
    budget: &mut Budget,
) -> Result<Explanation, AdmittedWireError> {
    let inputs = schema::array(&input["facts"])?;
    let mut facts = budget.vector(inputs.len())?;
    for fact in inputs {
        let value = budget.fact(&fact["value"])?;
        originals.map.fact_identity(&value, context)?;
        facts.push(Fact {
            value,
            origin: if fact["origin"].is_null() {
                None
            } else {
                Some(originals.span(&fact["origin"])?)
            },
            clipped_fields: budget.field(fact, "clipped_fields")?,
            knowledge: schema::knowledge(fact)?,
        });
    }
    let causes = budget.field(input, "causes")?;
    let input_proposals = schema::array(&input["proposals"])?;
    let mut proposals = budget.vector(input_proposals.len())?;
    for p in input_proposals {
        proposals.push(proposal(originals, p, budget)?);
    }
    let validation_sources = validation_sources(originals, input_proposals, budget)?;
    let result = Explanation {
        reason,
        family: reason.family(),
        facts,
        causes,
        validation_sources,
        source_presentation: if text(input, "source_presentation")? == "excerpt" {
            SourcePresentation::Excerpt
        } else {
            SourcePresentation::LocationOnly
        },
        proposals,
        assistance_truncated: budget.field(input, "assistance_truncated")?,
        assistance_work: budget.field(input, "assistance_work")?,
    };
    schema::retained_facts(&result, presentation)?;
    debug_assert!(result.facts.len() <= MAX_FACTS && result.causes.len() <= MAX_EDGES);
    let scratch = graph_workspace(result.facts.len(), result.causes.len());
    budget.reserve(scratch)?;
    let checked = result
        .validate()
        .map_err(invalid)
        .and_then(|()| schema::cause_depth(&result));
    budget.release(scratch);
    checked?;
    Ok(result)
}
fn proposal(
    originals: &Original<'_, '_>,
    input: &Value,
    budget: &mut Budget,
) -> Result<Proposal, AdmittedWireError> {
    let mut edits = budget.vector(schema::array(&input["edits"])?.len())?;
    for edit in schema::array(&input["edits"])? {
        edits.push(SourceEdit {
            span: originals.span(&edit["location"])?,
            replacement: budget.field(edit, "replacement")?,
        });
    }
    let mut preview_changes = budget.vector(schema::array(&input["preview_changes"])?.len())?;
    for range in schema::array(&input["preview_changes"])? {
        let (start, end) = schema::pair(range)?;
        preview_changes.push(start..end);
    }
    let v = &input["validation"];
    let validation = if v.is_null() {
        None
    } else {
        Some((
            if text(v, "scope")? == "constraint" {
                ValidationScope::Constraint
            } else {
                ValidationScope::EnclosingBody
            },
            if text(v, "result")? == "checked" {
                ValidationResult::Checked
            } else {
                ValidationResult::Incomplete
            },
        ))
    };
    Ok(Proposal {
        kind: match text(input, "kind")? {
            "hint" => ProposalKind::Hint,
            "example" => ProposalKind::Example,
            _ => ProposalKind::Template,
        },
        preferred: false,
        needs_ownership_check: true,
        message: budget.field(input, "message")?,
        preview: budget.field(input, "preview")?,
        preview_changes,
        assumption: budget.field(input, "assumption")?,
        edits,
        evidence: budget.field(input, "evidence")?,
        validation,
    })
}
fn validation_sources(
    originals: &Original<'_, '_>,
    proposals: &[Value],
    budget: &mut Budget,
) -> Result<Vec<Span>, AdmittedWireError> {
    let validated = || proposals.iter().filter(|p| !p["validation"].is_null());
    let Some(first) = validated().next() else {
        return Ok(Vec::new());
    };
    fn revisions(p: &Value) -> Result<&[Value], WireError> {
        schema::array(&p["validation"]["source_revisions"])
    }
    let first_revisions = revisions(first)?;
    let mut same = true;
    for p in validated() {
        let current = revisions(p)?;
        if current.len() != first_revisions.len() {
            same = false;
        }
        for (a, b) in current.iter().zip(first_revisions) {
            if originals.revision(a)? != originals.revision(b)? {
                same = false;
            }
        }
    }
    if same {
        if first_revisions.is_empty()
            && validated().any(|p| p["edits"].as_array().is_some_and(|a| !a.is_empty()))
        {
            return Err(invalid("empty validation sources for retained edits").into());
        }
        let mut result = budget.vector(first_revisions.len())?;
        for revision in first_revisions {
            result.push(originals.revision(revision)?);
        }
        return Ok(result);
    }
    for p in validated() {
        let revisions = revisions(p)?;
        let edits = schema::array(&p["edits"])?;
        if revisions.len() != edits.len() {
            return Err(invalid("inconsistent proposal validation sources").into());
        }
        for (revision, edit) in revisions.iter().zip(edits) {
            let revision = originals.revision(revision)?;
            let edit = originals.span(&edit["location"])?;
            if (revision.file(), revision.revision()) != (edit.file(), edit.revision()) {
                return Err(invalid("inconsistent proposal validation sources").into());
            }
        }
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests;
