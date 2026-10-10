//! Cross-object joins between admitted capsule records and checked originals.
use super::*;
use rava_compiler::package::captured::{Capture2, CapturedSourceKind, RestoredCapture};
use rava_host::test_capsule::{Binding2, OriginalSource2, SourceKind2};
use rava_source::{Span, configuration::CheckedConfiguration};

fn require(condition: bool, detail: &str) -> Result<(), Vec<Diagnostic>> {
    condition.then_some(()).ok_or_else(|| vec![fault(detail)])
}
fn original(pair: (u64, u64)) -> OriginalSource2 {
    OriginalSource2 {
        file: pair.0,
        revision: pair.1,
    }
}

/// The caller first admits the complete Binding2 and decodes Capture2 against
/// this host-selected Configuration. This checks their shared authority inputs.
pub(super) fn capture(
    binding: &Binding2,
    capture: &Capture2,
    selected: &CheckedConfiguration,
) -> Result<(), Vec<Diagnostic>> {
    require(
        binding.configuration.canonical.as_bytes() == selected.canonical_bytes()
            && binding.configuration.digest == selected.digest().as_str()
            && binding.configuration.catalog_digest == selected.catalog().digest().as_str()
            && binding.target == selected.record().target,
        "The captured test Configuration differs from the host-selected Configuration.",
    )?;
    require(
        binding.root.path == capture.root_path_bytes()
            && binding.root_manifest == capture.root_manifest_original().map(original),
        "The captured authority root or Application manifest differs from the prepared test.",
    )
}

/// Every captured original must appear exactly once, with the same bytes and
/// role. Resolved module keys come from the matching checked export.
pub(super) fn originals(
    binding: &Binding2,
    restored: &RestoredCapture,
) -> Result<(), Vec<Diagnostic>> {
    let example = usize::from(matches!(binding.test, TestIdentity::Example(_)));
    require(
        binding.sources.rows().len() == restored.sources().len().saturating_add(example),
        "The prepared test and restored capture have different source inventories.",
    )?;
    for source in restored.sources() {
        let row = binding
            .original(original(source.original()))
            .ok_or_else(|| {
                vec![fault(
                    "A captured original is absent from the prepared test.",
                )]
            })?;
        let kind = match source.kind() {
            CapturedSourceKind::Manifest => SourceKind2::Manifest,
            CapturedSourceKind::Project | CapturedSourceKind::Standard => SourceKind2::Module,
        };
        require(
            row.kind == kind
                && row.name == source.snapshot().name()
                && row.text == source.snapshot().text(),
            "A prepared original differs from its captured source name, bytes or role.",
        )?;
    }
    Ok(())
}
pub(super) fn sources(
    binding: &Binding2,
    restored: &RestoredCapture,
    export: &Export,
) -> Result<(), Vec<Diagnostic>> {
    require(
        binding.export_digest == export.digest() && binding.snapshot == export.snapshot(),
        "The worker's checked export differs from its prepared identity.",
    )?;
    originals(binding, restored)?;
    for source in restored
        .sources()
        .iter()
        .filter(|source| source.kind() != CapturedSourceKind::Manifest)
    {
        let row = binding
            .original(original(source.original()))
            .expect("joined captured original");
        let snapshot = source.snapshot();
        let checked = export
            .sources
            .physical_source((snapshot.file(), snapshot.revision()))
            .ok_or_else(|| {
                vec![fault(
                    "A captured module is absent from the checked export.",
                )]
            })?;
        require(
            row.key == checked.key
                && row.digest == checked.digest
                && checked.snapshot.text() == snapshot.text(),
            "A prepared module differs from its checked logical source identity.",
        )?;
    }
    Ok(())
}

pub(super) fn declaration(
    binding: &Binding2,
    restored: &RestoredCapture,
    export: &Export,
    selected: Option<Span>,
) -> Result<(), Vec<Diagnostic>> {
    let Some(span) = selected else {
        return require(
            binding.declaration.is_none(),
            "The prepared test has an unexpected declaration anchor.",
        );
    };
    let physical = export
        .sources
        .physical_source((span.file(), span.revision()))
        .ok_or_else(|| {
            vec![fault(
                "The selected declaration lacks its checked original source.",
            )]
        })?;
    let captured = restored
        .sources()
        .iter()
        .find(|source| {
            source.snapshot().file() == span.file()
                && source.snapshot().revision() == span.revision()
        })
        .ok_or_else(|| {
            vec![fault(
                "The selected declaration is absent from the restored original inventory.",
            )]
        })?;
    physical
        .snapshot
        .slice(span)
        .map_err(|_| vec![fault("The selected declaration range is stale.")])?;
    require(
        binding.declaration.as_ref().is_some_and(|declared| {
            declared.source == physical.key
                && declared.digest == physical.digest
                && declared.original == original(captured.original())
                && declared.start == span.range().start as u64
                && declared.end == span.range().end as u64
        }),
        "The selected declaration anchor differs from the captured test.",
    )
}

pub(super) fn example<'a>(
    binding: &'a Binding2,
    input: &export::ExampleInput,
    expected_key: &str,
) -> Result<&'a capsule::SourceInput2, Vec<Diagnostic>> {
    let mut examples = binding
        .sources
        .rows()
        .iter()
        .filter(|row| row.kind == SourceKind2::Example);
    let row = examples
        .next()
        .ok_or_else(|| vec![fault("The generated example original is absent.")])?;
    require(
        examples.next().is_none(),
        "The prepared test contains more than one generated example.",
    )?;
    require(
        binding.example_input.as_ref().is_some_and(|payload| {
            payload.text == input.generated.text() && payload.sha256 == row.digest
        }) && row.key == expected_key
            && row.name == input.generated.name()
            && row.text == input.generated.text(),
        "The captured example differs from its selected documentation source.",
    )?;
    Ok(row)
}

// The core descriptor clones labels and grant names into a growing parameter
// vector. Admit its old/new vector overlap beside all live preparation metadata.
fn descriptor_metadata(program: &rava_core::VerifiedProgram) -> usize {
    use std::mem::size_of;
    let Some(function) = program.entry().map(|entry| &program.functions()[entry.0]) else {
        return size_of::<rava_core::entry::TestEntry>();
    };
    let count = function.parameters.len();
    let vector = if count == 0 {
        0
    } else {
        count
            .max(4)
            .saturating_mul(3)
            .saturating_mul(size_of::<rava_core::entry::Parameter>())
    };
    function.parameters.iter().fold(
        size_of::<rava_core::entry::TestEntry>().saturating_add(vector),
        |bytes, parameter| {
            bytes
                .saturating_add(parameter.label.len())
                .saturating_add(program.type_name(parameter.ty).len())
        },
    )
}
pub(super) fn descriptor(
    binding: &Binding2,
    program: &rava_core::VerifiedProgram,
    retained: usize,
) -> Result<(), Vec<Diagnostic>> {
    let peak = retained.saturating_add(descriptor_metadata(program));
    if peak > capsule::MAX_RESOLVED_METADATA {
        return Err(super::resolved::limit(peak));
    }
    let descriptor = program.selected_test_entry().map_err(|error| vec![error])?;
    require(assertion(descriptor.assertion) == binding.assertion
        && descriptor.entry.parameters.len() == binding.parameters.len()
        && descriptor.entry.parameters.iter().zip(&binding.parameters).all(|(checked, prepared)| {
            matches!(&checked.source, rava_core::entry::Input::Grant(kind) if kind == &prepared.kind)
                && checked.label == prepared.label
        }), "The checked test descriptor differs from the prepared capsule.")
}

#[cfg(test)]
mod tests;
