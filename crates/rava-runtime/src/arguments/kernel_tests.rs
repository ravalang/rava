//! Operation, ownership and fault-boundary tests through the runtime dispatcher.
use super::*;
use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind};

const NAT: u32 = RECORD_KIND_BASE;
const INDEX: u32 = NAT + 1;
const BYTES: u32 = NAT + 2;
const BYTE_LINK: u32 = NAT + 3;
const STRING_LINK: u32 = NAT + 4;
const ARGUMENTS: u32 = NAT + 5;
const BYTE_LIST: u32 = VARIANT_KIND_BASE;
const STRING_LIST: u32 = BYTE_LIST + 1;
const ISSUE: u32 = BYTE_LIST + 2;
const ARGUMENT_RESULT: u32 = BYTE_LIST + 3;
const STRING_RESULT: u32 = BYTE_LIST + 4;

fn record(runtime: &mut Runtime, kind: u32, name: &str, role: u32, fields: &[(&str, u32)]) {
    runtime.schema_begin(kind, fields.len()).unwrap();
    for ch in name.chars() {
        runtime.schema_name(kind, None, ch as u32).unwrap();
    }
    for (index, (name, kind_value)) in fields.iter().enumerate() {
        runtime.schema_field(kind, index, *kind_value).unwrap();
        for ch in name.chars() {
            runtime.schema_name(kind, Some(index), ch as u32).unwrap();
        }
    }
    metadata(runtime, kind, role, name);
}
fn variant(runtime: &mut Runtime, kind: u32, name: &str, role: u32, cases: &[(&str, u32)]) {
    runtime.variant_schema_begin(kind, cases.len()).unwrap();
    for ch in name.chars() {
        runtime.variant_schema_name(kind, None, ch as u32).unwrap();
    }
    for (index, (name, payload)) in cases.iter().enumerate() {
        runtime.variant_schema_case(kind, index, *payload).unwrap();
        for ch in name.chars() {
            runtime
                .variant_schema_name(kind, Some(index), ch as u32)
                .unwrap();
        }
    }
    metadata(runtime, kind, role, name);
}
fn metadata(runtime: &mut Runtime, kind: u32, role: u32, name: &str) {
    runtime.type_role(kind, role).unwrap();
    for ch in name.chars() {
        runtime.type_label(kind, ch as u32).unwrap();
    }
}
fn fixture(enter: bool) -> Runtime {
    let mut runtime = Runtime::with_heap_budget(
        Limits {
            values: 100_000,
            frames: 8,
            bits: 4096,
            steps: None,
        },
        64 << 20,
    );
    record(&mut runtime, NAT, "Nat", 6, &[("value", 0)]);
    record(&mut runtime, INDEX, "Index", 7, &[("value", NAT)]);
    record(&mut runtime, BYTES, "Bytes", 33, &[("_storage", 2)]);
    record(
        &mut runtime,
        BYTE_LINK,
        "ByteLink",
        3,
        &[("left", BYTES), ("right", BYTE_LIST)],
    );
    record(
        &mut runtime,
        STRING_LINK,
        "StringLink",
        3,
        &[("left", 4), ("right", STRING_LIST)],
    );
    record(
        &mut runtime,
        ARGUMENTS,
        "Rava.Arguments.Arguments",
        37,
        &[("values", BYTE_LIST)],
    );
    variant(
        &mut runtime,
        BYTE_LIST,
        "ByteList",
        4,
        &[("Empty", NO_PAYLOAD), ("Cons", BYTE_LINK)],
    );
    variant(
        &mut runtime,
        STRING_LIST,
        "StringList",
        4,
        &[("Empty", NO_PAYLOAD), ("Cons", STRING_LINK)],
    );
    variant(
        &mut runtime,
        ISSUE,
        "Rava.Arguments.ArgumentIssue",
        0,
        &[
            ("TooMany", NO_PAYLOAD),
            ("TooLarge", NO_PAYLOAD),
            ("ContainsNul", INDEX),
            ("InvalidEncoding", INDEX),
        ],
    );
    variant(
        &mut runtime,
        ARGUMENT_RESULT,
        "ArgumentResult",
        2,
        &[("Perfect", ARGUMENTS), ("Imperfect", ISSUE)],
    );
    variant(
        &mut runtime,
        STRING_RESULT,
        "StringResult",
        2,
        &[("Perfect", STRING_LIST), ("Imperfect", ISSUE)],
    );
    for (kind, name, symbol_kind, public) in [
        (ARGUMENTS, "KernelArguments", SymbolKind::Builtin, false),
        (ISSUE, "ArgumentIssue", SymbolKind::Variant, true),
    ] {
        runtime
            .type_nominal(
                kind,
                rava_core::NominalIdentity {
                    declaration: SymbolKey {
                        module: ModuleIdentity::Standard {
                            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                            domain: "Rava.Arguments".into(),
                        },
                        kind: symbol_kind,
                        name: vec![name.into()],
                    },
                    arguments: vec![],
                    public,
                },
            )
            .unwrap();
    }
    if enter {
        runtime.enter().unwrap();
    }
    runtime
}
fn bytes_list(runtime: &mut Runtime, values: &[Vec<u8>]) -> u64 {
    let handles = values
        .iter()
        .map(|value| runtime.wrapped_bytes(BYTES, value).unwrap())
        .collect::<Vec<_>>();
    runtime.build_list(BYTE_LIST, &handles).unwrap()
}
fn outcome(runtime: &Runtime, value: u64, kind: u32) -> (usize, u64) {
    let result = runtime.variant(value, kind).unwrap();
    (result.case, result.payload.unwrap())
}
fn issue(runtime: &Runtime, value: u64, kind: u32) -> (usize, Option<usize>) {
    let (case, error) = outcome(runtime, value, kind);
    assert_eq!(case, 1);
    let error = runtime.variant(error, ISSUE).unwrap();
    (
        error.case,
        error.payload.map(|index| {
            use num_traits::ToPrimitive;
            let nat = runtime.rf(index, INDEX, 0).unwrap();
            runtime
                .get(runtime.rf(nat, NAT, 0).unwrap())
                .unwrap()
                .to_usize()
                .unwrap()
        }),
    )
}
fn original_bytes(runtime: &mut Runtime, value: u64) -> Vec<Vec<u8>> {
    let list = runtime
        .collection(134, &[(value, ARGUMENTS)], BYTE_LIST)
        .unwrap();
    runtime
        .list_values(list, BYTE_LIST)
        .unwrap()
        .iter()
        .map(|handle| runtime.byte_buffers[handle].to_vec())
        .collect()
}

#[test]
fn all_operations_preserve_empty_values_duplicates_order_and_exact_utf8() {
    for input in [
        vec![],
        vec![
            vec![],
            "e\u{301}".as_bytes().to_vec(),
            vec![],
            "e\u{301}".as_bytes().to_vec(),
        ],
    ] {
        let mut runtime = fixture(true);
        let source = bytes_list(&mut runtime, &input);
        let result = runtime
            .collection(133, &[(source, BYTE_LIST)], ARGUMENT_RESULT)
            .unwrap();
        let (case, arguments) = outcome(&runtime, result, ARGUMENT_RESULT);
        assert_eq!(case, 0);
        assert_eq!(original_bytes(&mut runtime, arguments), input);
        let converted = runtime
            .collection(135, &[(arguments, ARGUMENTS)], STRING_RESULT)
            .unwrap();
        let (case, list) = outcome(&runtime, converted, STRING_RESULT);
        assert_eq!(case, 0);
        let strings = runtime.list_values(list, STRING_LIST).unwrap();
        assert_eq!(
            strings
                .iter()
                .map(|handle| runtime.get_string(*handle).unwrap().as_bytes().to_vec())
                .collect::<Vec<_>>(),
            input
        );
    }
}
#[test]
fn construction_count_precedes_all_lengths_which_precede_first_nul() {
    let mut runtime = fixture(true);
    let too_large = runtime
        .wrapped_bytes(BYTES, &vec![0; MAX_ARGUMENT_BYTES + 1])
        .unwrap();
    let many = runtime
        .build_list(BYTE_LIST, &vec![too_large; MAX_ARGUMENTS + 1])
        .unwrap();
    let result = runtime
        .collection(133, &[(many, BYTE_LIST)], ARGUMENT_RESULT)
        .unwrap();
    assert_eq!(issue(&runtime, result, ARGUMENT_RESULT), (0, None));
    for values in [
        vec![vec![0], vec![1; MAX_ARGUMENT_BYTES]],
        vec![vec![1; MAX_ARGUMENT_BYTES + 1]],
    ] {
        let list = bytes_list(&mut runtime, &values);
        let result = runtime
            .collection(133, &[(list, BYTE_LIST)], ARGUMENT_RESULT)
            .unwrap();
        assert_eq!(issue(&runtime, result, ARGUMENT_RESULT), (1, None));
    }
    let list = bytes_list(&mut runtime, &[vec![1], vec![0], vec![0]]);
    let result = runtime
        .collection(133, &[(list, BYTE_LIST)], ARGUMENT_RESULT)
        .unwrap();
    assert_eq!(issue(&runtime, result, ARGUMENT_RESULT), (2, Some(1)));
}
#[test]
fn exact_semantic_maxima_are_admitted_with_sufficient_runtime_budget() {
    for input in [
        vec![vec![1; MAX_ARGUMENT_BYTES]],
        vec![vec![]; MAX_ARGUMENTS],
    ] {
        let mut runtime = fixture(true);
        let source = bytes_list(&mut runtime, &input);
        let result = runtime
            .collection(133, &[(source, BYTE_LIST)], ARGUMENT_RESULT)
            .unwrap();
        assert_eq!(outcome(&runtime, result, ARGUMENT_RESULT).0, 0);
        let captured = runtime.capture_argument_value(ARGUMENTS, &input).unwrap();
        assert_eq!(
            runtime.arguments_counts(captured, ARGUMENTS).unwrap(),
            (input.len(), input.iter().map(Vec::len).sum())
        );
    }
}
#[test]
fn invalid_utf8_is_lossless_and_conversion_reports_first_index_without_a_cache() {
    let mut runtime = fixture(true);
    let input = vec![b"private-value".to_vec(), vec![0xff], vec![0xfe]];
    let arguments = runtime.capture_argument_value(ARGUMENTS, &input).unwrap();
    let before = runtime.live;
    for _ in 0..2 {
        let result = runtime
            .collection(135, &[(arguments, ARGUMENTS)], STRING_RESULT)
            .unwrap();
        assert_eq!(issue(&runtime, result, STRING_RESULT), (3, Some(1)));
        assert!(
            !runtime
                .slots
                .iter()
                .any(|slot| matches!(&slot.value, Some(ManagedValue::String(_))))
        );
    }
    assert!(runtime.live > before);
    assert_eq!(original_bytes(&mut runtime, arguments), input);
}
#[test]
fn equality_counts_capture_and_task_transfer_retain_only_immutable_bytes() {
    let mut runtime = fixture(true);
    let mut input = vec![b"secret-payload".to_vec(), vec![], vec![0xff]];
    let a = runtime.capture_argument_value(ARGUMENTS, &input).unwrap();
    let b = runtime.capture_argument_value(ARGUMENTS, &input).unwrap();
    input[0].fill(b'x');
    let different = runtime.capture_argument_value(ARGUMENTS, &input).unwrap();
    assert!(runtime.values_equal(a, b, ARGUMENTS).unwrap());
    assert!(!runtime.values_equal(a, different, ARGUMENTS).unwrap());
    let read_only: &Runtime = &runtime;
    let before = read_only.steps;
    assert_eq!(read_only.arguments_counts(a, ARGUMENTS).unwrap(), (3, 15));
    assert_eq!(read_only.steps, before);
    let rendered = runtime.render_record(a, ARGUMENTS).unwrap();
    assert!(rendered.contains('3') && rendered.contains("15"));
    assert!(
        !rendered.contains("secret-payload")
            && !rendered.contains("values")
            && !rendered.contains("KernelArguments")
    );
    assert!(runtime.start_record(ARGUMENTS).is_err());
    assert!(runtime.project_record(a, ARGUMENTS, 0, BYTE_LIST).is_err());
    assert!(runtime.ordered_compare(a, b, ARGUMENTS).is_err());
    let wire = runtime.snapshot(&[(a, ARGUMENTS)], 1 << 20).unwrap();
    let mut child = Runtime::default();
    child.install_task_schemas(&runtime.task_schemas());
    child.enter().unwrap();
    let transferred = child
        .collection_transaction(|child| child.import_snapshot(&wire, a, ARGUMENTS))
        .unwrap();
    assert_eq!(
        original_bytes(&mut child, transferred),
        vec![b"secret-payload".to_vec(), vec![], vec![0xff]]
    );
    let scratch = runtime.collection_temporary;
    runtime.arguments_counts(a, ARGUMENTS).unwrap();
    runtime.arguments_equal(a, b, ARGUMENTS).unwrap();
    assert_eq!(runtime.collection_temporary, scratch);
}
#[test]
fn every_operation_step_boundary_rolls_back_all_partial_managed_values() {
    for code in 133..=135 {
        let make = || {
            let mut runtime = fixture(true);
            let bytes = vec![b"first".to_vec(), b"second".to_vec()];
            let (input, kind, out) = if code == 133 {
                (bytes_list(&mut runtime, &bytes), BYTE_LIST, ARGUMENT_RESULT)
            } else {
                (
                    runtime.capture_argument_value(ARGUMENTS, &bytes).unwrap(),
                    ARGUMENTS,
                    if code == 134 {
                        BYTE_LIST
                    } else {
                        STRING_RESULT
                    },
                )
            };
            (runtime, input, kind, out)
        };
        let (mut success, input, kind, out) = make();
        let start = success.steps;
        success.collection(code, &[(input, kind)], out).unwrap();
        let cost = success.steps - start;
        for allowance in 0..cost {
            let (mut runtime, input, kind, out) = make();
            let before = (
                runtime.live,
                runtime.charged_bytes,
                runtime.byte_buffers.len(),
            );
            runtime.limits.steps = Some(runtime.steps + allowance);
            assert!(matches!(
                runtime.collection(code, &[(input, kind)], out),
                Err(RuntimeError::Limit(_))
            ));
            assert_eq!(
                (
                    runtime.live,
                    runtime.charged_bytes,
                    runtime.byte_buffers.len()
                ),
                before,
                "opcode {code} allowance {allowance}"
            );
        }
        for available in [0, 32, 64, 128] {
            let (mut runtime, input, kind, out) = make();
            let before = (
                runtime.live,
                runtime.charged_bytes,
                runtime.byte_buffers.len(),
            );
            runtime.heap_budget = runtime.charged_bytes + available;
            assert!(runtime.collection(code, &[(input, kind)], out).is_err());
            assert_eq!(
                (
                    runtime.live,
                    runtime.charged_bytes,
                    runtime.byte_buffers.len()
                ),
                before
            );
        }
    }
}
#[test]
fn entry_faults_including_final_retention_settle_every_frame_and_buffer() {
    let parameters = vec![("data".into(), ARGUMENTS)];
    let input = vec![b"capture".to_vec()];
    let mut success = fixture(false);
    success.mutable = true;
    let start = success.steps;
    success.entry_arguments(&parameters, &input).unwrap();
    let cost = success.steps - start;
    for allowance in 0..cost {
        let mut runtime = fixture(false);
        runtime.mutable = true;
        runtime.limits.steps = Some(runtime.steps + allowance);
        assert!(
            runtime.entry_arguments(&parameters, &input).is_err(),
            "allowance {allowance}"
        );
        assert_eq!(
            (
                runtime.frame_count(),
                runtime.live,
                runtime.charged_bytes,
                runtime.pending.len(),
                runtime.byte_buffers.len()
            ),
            (0, 0, 0, 0, 0),
            "allowance {allowance}"
        );
    }
    let mut runtime = fixture(false);
    assert!(matches!(
        runtime.entry_arguments(&[], &input),
        Err(RuntimeError::Launch(_))
    ));
    assert_eq!(runtime.frame_count(), 0);
    assert!(runtime.entry_arguments(&[], &[]).unwrap().is_empty());
}
#[test]
fn byte_work_grows_linearly_and_is_charged_for_equality_and_repeated_conversion() {
    let mut costs = vec![];
    for length in [4096, 8192, 16384] {
        let mut runtime = fixture(true);
        let input = vec![vec![b'x'; length]];
        let a = runtime.capture_argument_value(ARGUMENTS, &input).unwrap();
        let b = runtime.capture_argument_value(ARGUMENTS, &input).unwrap();
        let start = runtime.steps;
        assert!(runtime.arguments_equal(a, b, ARGUMENTS).unwrap());
        costs.push(runtime.steps - start);
        let start = runtime.steps;
        runtime
            .collection(135, &[(a, ARGUMENTS)], STRING_RESULT)
            .unwrap();
        let first = runtime.steps - start;
        let start = runtime.steps;
        runtime
            .collection(135, &[(a, ARGUMENTS)], STRING_RESULT)
            .unwrap();
        assert_eq!(runtime.steps - start, first);
    }
    assert!(costs[0] >= 64);
    assert!(
        costs
            .windows(2)
            .all(|pair| pair[1] > pair[0] && pair[1] <= pair[0] * 2)
    );
}
