use super::*;
use rava_source::identity::InlineParameter;

fn map_nodes<K, V>(count: usize) -> usize {
    let nodes = if count == 0 { 0 } else { 1 + (count - 1) / 5 };
    nodes * (16 * size_of::<usize>() + 11 * (size_of::<K>() + size_of::<V>()))
}
fn json_heap(value: &Value) -> usize {
    match value {
        Value::String(value) => value.capacity(),
        Value::Array(values) => {
            values.capacity() * size_of::<Value>() + values.iter().map(json_heap).sum::<usize>()
        }
        Value::Object(values) => {
            map_nodes::<String, Value>(values.len().max(1))
                + values
                    .iter()
                    .map(|(key, value)| key.capacity() + json_heap(value))
                    .sum::<usize>()
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => 0,
    }
}
fn key_heap(key: &SymbolKey) -> usize {
    let module = match &key.module {
        ModuleIdentity::Project { domain } => domain.capacity(),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => instance.capacity() + domain.capacity(),
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => bundle_digest.capacity() + domain.capacity(),
        ModuleIdentity::Core { catalog_digest } => catalog_digest.capacity(),
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::capacity),
    };
    module
        + key.name.capacity() * size_of::<String>()
        + key.name.iter().map(String::capacity).sum::<usize>()
}
fn form_heap(form: &InlineType) -> usize {
    match form {
        InlineType::Named {
            declaration,
            arguments,
            ..
        } => {
            key_heap(declaration)
                + arguments.capacity() * size_of::<InlineType>()
                + arguments.iter().map(form_heap).sum::<usize>()
        }
        InlineType::Parameter { owner, .. } => key_heap(owner),
        InlineType::Function {
            parameters,
            result,
            effects,
        } => {
            parameters.capacity() * size_of::<InlineParameter>()
                + parameters
                    .iter()
                    .map(|parameter| parameter.label.capacity() + form_heap(&parameter.ty))
                    .sum::<usize>()
                + size_of::<InlineType>()
                + form_heap(result)
                + effects.capacity() * size_of::<String>()
                + effects.iter().map(String::capacity).sum::<usize>()
        }
        InlineType::Validated {
            value,
            rule,
            fingerprint,
        } => size_of::<InlineType>() + form_heap(value) + key_heap(rule) + fingerprint.capacity(),
        InlineType::Opaque { .. } => 0,
    }
}

#[test]
fn whole_export_receipt_matches_independent_finished_json_and_typed_owners() {
    use rava_diagnostics::test_sources::{PhysicalId, PhysicalSource};
    let input = SourceStore::default().add("/owner-export.rava", b"domain Library\n## @rava 1\n## An original example.\n## @example retained illustrative\n## ```rava\n## illustrative input\n## ```\npublic def answer() ret Int =\n  return 42\n## @rava 1\n## @test\ndef works(clock of Clock) ret Bool =\n  return true\n", SourceLimit::default()).unwrap();
    let checked = rava_compiler::metadata::checked_source(
        input,
        &rava_compiler::standard::StandardContext::from_root("/absent/unused-standard"),
        View::Local,
    )
    .unwrap();
    let caller = 4096;
    let ordinary = assemble(&checked, View::Local).unwrap();
    let admitted = assemble_with_retained(&checked, View::Local, caller).unwrap();
    let export = admitted.export();
    assert_eq!(ordinary.canonical_bytes(), export.canonical_bytes());
    assert_eq!(export.examples.len(), 1);
    assert_eq!(export.tests.len(), 1);
    assert_eq!(export.tests[0].entry.parameters.len(), 1);

    let physical = export
        .sources
        .physical
        .sources()
        .map(|row| {
            row.snapshot.name().len()
                + 3 * 64
                + 8 * (size_of::<PhysicalSource>()
                    + size_of::<(PhysicalId, usize)>()
                    + size_of::<(String, usize)>())
        })
        .sum::<usize>();
    let sources = map_nodes::<String, RetainedSource>(export.sources.sources.len())
        + export
            .sources
            .sources
            .iter()
            .map(|(key, value)| key.capacity() + value.key.capacity() + value.digest.capacity())
            .sum::<usize>()
        + physical;
    let examples = export.examples.capacity() * size_of::<ExampleInput>()
        + export
            .examples
            .iter()
            .map(|input| {
                let lines = input
                    .generated
                    .text()
                    .bytes()
                    .filter(|byte| matches!(*byte, b'\n' | b'\r'))
                    .count();
                key_heap(&input.owner)
                    + input.example.id.capacity()
                    + input.example.text.capacity()
                    + input.example.segments.capacity() * size_of::<source_map::Segment>()
                    + size_of::<SourceSnapshot>()
                    + 16 * size_of::<usize>()
                    + 2 * input.generated.name().len()
                    + 4 * (1 + lines) * size_of::<usize>()
            })
            .sum::<usize>();
    let tests = export.tests.capacity() * size_of::<SelectedTest>()
        + export
            .tests
            .iter()
            .map(|test| {
                key_heap(&test.key)
                    + test.entry.parameters.capacity()
                        * size_of::<rava_compiler::metadata::CheckedTestParameter>()
                    + test
                        .entry
                        .parameters
                        .iter()
                        .map(|parameter| {
                            parameter.label.capacity() + form_heap(&parameter.capability_type)
                        })
                        .sum::<usize>()
                    + test.entry.effects.capacity() * size_of::<String>()
                    + test
                        .entry
                        .effects
                        .iter()
                        .map(String::capacity)
                        .sum::<usize>()
            })
            .sum::<usize>();
    let expected = size_of::<AdmittedExport>()
        + json_heap(&export.document)
        + sources
        + examples
        + tests
        + export.canonical.capacity()
        + export.digest.capacity();
    assert_eq!(admitted.metadata_bytes(), expected);
    reader::validate(export.document(), &export.sources).unwrap();
    assert!(
        expected
            < rava_compiler::metadata::projected_json_storage(export.document(), usize::MAX)
                .unwrap(),
        "projection scratch remains a separate larger allowance"
    );
}
