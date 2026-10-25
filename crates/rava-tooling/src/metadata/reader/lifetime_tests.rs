use super::*;
use crate::configured_fixture as fixture;
use rava_compiler::metadata::View;
use rava_source::SourceSnapshot;
use std::{cell::Cell, mem::size_of, sync::Arc};

fn with_export(view: View, visit: impl FnOnce(&export::Export, usize, &Arc<SourceSnapshot>)) {
    let fixture = fixture::Fixture::new(false);
    fixture.put(
        "rava.toml",
        &format!("{}[modules]\nLibrary='app.rava'\n", fixture::HEADER),
    );
    fixture.put("app.rava", "domain Library\n## @rava 1\n## A retained alias.\npublic alias Count to Int\npublic type PairBox with any Z, A has\n  second of A\n  and first of Z\npublic type Chain with any T is either\n  End\n  or Link with Pair of T and (Chain of (T))\npublic def keep with any Z, A(from item of PairBox of (Z, A)) ret PairBox of (Z, A) =\n  return item\n## @rava 1\n## An original example.\n## @example retained illustrative\n## ```rava\n## illustrative input\n## ```\npublic def answer() ret Int =\n  return 42\n## @rava 1\n## @test\ndef works(clock of Clock) ret Bool =\n  return true\n");
    let session = fixture.session();
    let package = session
        .update_lock(&fixture.manifest(), None, &fixture.standard, false, 0)
        .unwrap();
    let input = package
        .resolved_sources()
        .unwrap()
        .sources()
        .iter()
        .find(|source| source.snapshot().name().ends_with("/app.rava"))
        .unwrap()
        .snapshot()
        .clone();
    let checked =
        rava_compiler::metadata::checked_package_with_retained(&package, view, 0).unwrap();
    let caller = package.metadata_bytes() + checked.metadata_bytes();
    let admitted = export::assemble_with_retained(checked.checked(), view, caller).unwrap();
    let baseline = caller + admitted.metadata_bytes();
    visit(admitted.export(), baseline, &input);
}

#[test]
fn complete_generic_core_reader_preserves_wire_and_exact_shared_headroom() {
    for view in [View::Local, View::Public] {
        with_export(view, |export, baseline, input| {
            let document = export.document();
            let types = document["types"].as_array().unwrap();
            assert!(types.len() > 128, "complete Core closure is retained");
            assert!(types.iter().any(|row| row["form"]["kind"] == "parameter"));
            assert!(types.iter().any(|row| {
                row["form"]["kind"] == "named"
                    && row["form"]["arguments"]
                        .as_array()
                        .is_some_and(|args| args.len() == 2)
            }));
            assert!(
                document["symbols"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| { row["key"]["name"] == serde_json::json!(["PairBox", "first"]) })
            );
            let original_document = document.as_object().unwrap() as *const _;
            let original_canonical = export.canonical_bytes().as_ptr();
            let original_source = Arc::as_ptr(input);
            validate(document, &export.sources).unwrap();
            assert_eq!(
                read(export.canonical_bytes(), &export.sources).unwrap(),
                *document
            );

            let mut measured = Memory::new_optional(baseline, None).unwrap();
            validate_with_memory(document, &export.sources, &mut measured).unwrap();
            let scratch = measured.peak() - baseline;
            assert!(scratch > 0);
            assert_eq!(measured.used(), baseline);
            for _ in 0..3 {
                validate_with_memory(document, &export.sources, &mut measured).unwrap();
                assert_eq!(measured.used(), baseline);
                assert_eq!(measured.peak(), baseline + scratch);
            }
            let maximum = crate::metadata::retention::MAXIMUM;
            let mut exact = Memory::new_optional(maximum - scratch, None).unwrap();
            validate_with_memory(document, &export.sources, &mut exact).unwrap();
            assert_eq!(exact.peak(), maximum);
            assert_eq!(exact.used(), maximum - scratch);
            let mut short = Memory::new_optional(maximum - scratch + 1, None).unwrap();
            assert_eq!(
                validate_with_memory(document, &export.sources, &mut short),
                Err(ReadError::Limit)
            );
            assert_eq!(short.used(), maximum - scratch + 1);
            assert_eq!(document.as_object().unwrap() as *const _, original_document);
            assert_eq!(export.canonical_bytes().as_ptr(), original_canonical);
            assert_eq!(Arc::as_ptr(input), original_source);
        });
    }
}

#[test]
fn temporary_owner_scope_drops_successful_and_refused_staging_before_release() {
    struct Owner<'a> {
        text: String,
        dropped: &'a Cell<bool>,
    }
    impl Drop for Owner<'_> {
        fn drop(&mut self) {
            assert!(!self.text.is_empty());
            self.dropped.set(true);
        }
    }
    let baseline = 4096;
    let mut memory = Memory::new_optional(baseline, None).unwrap();
    let dropped = Cell::new(false);
    retention::temporary(&mut memory, |memory| {
        let _owner = Owner {
            text: memory
                .text("retained temporary owner")
                .map_err(|_| ReadError::Limit)?,
            dropped: &dropped,
        };
        Ok(())
    })
    .unwrap();
    assert!(dropped.get());
    assert_eq!(memory.used(), baseline);
    let scratch = memory.peak() - baseline;
    for outcome in [ReadError::Reference, ReadError::Limit] {
        dropped.set(false);
        let result = retention::temporary(&mut memory, |memory| {
            let _owner = Owner {
                text: memory
                    .text("retained temporary owner")
                    .map_err(|_| ReadError::Limit)?,
                dropped: &dropped,
            };
            if outcome == ReadError::Limit {
                retention::reserve(memory, memory.remaining() + 1)?;
            }
            Err(outcome)
        });
        assert_eq!(result, Err(outcome));
        assert!(dropped.get());
        assert_eq!(memory.used(), baseline);
        assert_eq!(memory.peak(), baseline + scratch);
    }
}

#[test]
fn late_graph_refusals_keep_live_indexes_and_restore_the_complete_caller() {
    with_export(View::Local, |export, baseline, input| {
        let original = export.document();
        let original_pointer = original.as_object().unwrap() as *const _;
        let source_pointer = Arc::as_ptr(input);
        let key = serde_json::json!(["PairBox", "first"]);
        let module = &original["inputs"]["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["module"]["domain"] == "Library")
            .unwrap()["module"];
        let mut field_mismatch = original.clone();
        let bool_id = field_mismatch["types"]
            .as_array()
            .unwrap()
            .iter()
            .position(|row| {
                row["form"]["kind"] == "named"
                    && row["form"]["declaration"]["module"]["origin"] == "core"
                    && row["form"]["declaration"]["name"] == serde_json::json!(["Bool"])
            })
            .unwrap();
        field_mismatch["symbols"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["key"]["module"] == *module && row["key"]["name"] == key)
            .unwrap()["type"] = bool_id.into();
        let mut signature_mismatch = original.clone();
        let int_id = signature_mismatch["types"]
            .as_array()
            .unwrap()
            .iter()
            .position(|row| {
                row["form"]["kind"] == "named"
                    && row["form"]["declaration"]["module"]["origin"] == "core"
                    && row["form"]["declaration"]["name"] == serde_json::json!(["Int"])
            })
            .unwrap();
        signature_mismatch["operations"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| {
                row["symbol"]["key"]["module"] == *module
                    && row["symbol"]["key"]["name"] == serde_json::json!(["keep"])
            })
            .unwrap()["signature"]["result"] = int_id.into();
        for document in [&field_mismatch, &signature_mismatch] {
            assert_eq!(
                validate(document, &export.sources),
                Err(ReadError::Reference)
            );
            // These two complete mutated documents remain with the genuine
            // export throughout the late graph refusal.
            let copied = [&field_mismatch, &signature_mismatch]
                .into_iter()
                .map(|value| {
                    size_of::<Value>()
                        + crate::metadata::retention::json_heap_storage(value, usize::MAX).unwrap()
                })
                .sum::<usize>();
            let retained = baseline + copied;
            let mut memory = Memory::legacy_optional(None);
            memory.reserve(retained).unwrap();
            assert_eq!(
                validate_with_memory(document, &export.sources, &mut memory),
                Err(ReadError::Reference)
            );
            assert_eq!(memory.used(), retained);
            assert_eq!(original.as_object().unwrap() as *const _, original_pointer);
            assert_eq!(Arc::as_ptr(input), source_pointer);
        }
        validate(original, &export.sources).unwrap();
        assert_eq!(
            read(export.canonical_bytes(), &export.sources).unwrap(),
            *original
        );
    });
}
