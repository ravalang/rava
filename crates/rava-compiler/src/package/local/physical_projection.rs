//! Original physical definition targets from checked caller routes.
use super::{CheckedSourceGraph, PhysicalSourceId};
use rava_source::Span;

/// Checked occurrence forms retain either the name token range or the full
/// call/function expression. Whitespace is accepted between grammar tokens.
pub(crate) fn route_matches(mut text: &str, alias: &str) -> bool {
    text = text.trim_start_matches(char::is_whitespace);
    for keyword in ["call", "function"] {
        if let Some(rest) = text.strip_prefix(keyword)
            && rest.chars().next().is_some_and(char::is_whitespace)
        {
            text = rest.trim_start_matches(char::is_whitespace);
            break;
        }
    }
    text.strip_prefix(alias).is_some_and(|rest| {
        rest.trim_start_matches(char::is_whitespace)
            .starts_with('.')
    })
}

impl CheckedSourceGraph {
    /// Project a checked reference to the caller's original physical selection.
    /// Canonical target ownership comes from the captured definition, before
    /// consulting the authored alias occurrence.
    pub fn project_definition(&self, occurrence: Span, definition: Span) -> Option<Span> {
        let caller = self.source(PhysicalSourceId {
            file: occurrence.file(),
            revision: occurrence.revision(),
        })?;
        let defined = self.source(PhysicalSourceId {
            file: definition.file(),
            revision: definition.revision(),
        })?;
        let occurrence_text = caller.snapshot().slice(occurrence).ok()?;
        let definition_text = defined.snapshot().slice(definition).ok()?;
        let target = if caller.module() == defined.module() {
            caller
        } else {
            let physical = PhysicalSourceId::of(caller.snapshot());
            let imports = self.imports();
            let start = imports.partition_point(|route| route.physical_source() < physical);
            let end = imports.partition_point(|route| route.physical_source() <= physical);
            let direct = imports[start..end].iter().find(|route| {
                route.target() == defined.module() && route_matches(occurrence_text, route.alias())
            });
            match direct {
                Some(route) => self.source(route.physical_target())?,
                None => self.representative(PhysicalSourceId::of(defined.snapshot()))?,
            }
        };
        if target.module() != defined.module() {
            return None;
        }
        let mapped = target.snapshot().span(definition.range()).ok()?;
        (target.snapshot().slice(mapped).ok()? == definition_text).then_some(mapped)
    }
}
