//! The adapter call boundary that both engines share (Design 61 sections 4
//! and 5): values cross in both directions unchanged, invalid results fault
//! before publication, every limit admits its maximum and refuses one more,
//! reservations charge the logical heap before entry, a latched fault
//! discards a native success, and cancellation stops a call before entry,
//! at a checkpoint and before publication. Acceptance rows N07, N08 and
//! N12–N14.
use num_bigint::BigInt;
use num_rational::BigRational;
use rava_adapter_sdk::{
    AdapterFault, AdapterSet, Bytes, CallContext, Integer, Limits as AdapterLimits, Natural,
    Rational, Value,
};
use rava_host::transport::Cancellation;
use rava_runtime::{
    Handle, Limits, NO_PAYLOAD, RECORD_KIND_BASE, Runtime, RuntimeError, VARIANT_KIND_BASE,
};
use std::cell::{Cell, RefCell};

const DIGEST: &str = "5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b";

const READING: u32 = RECORD_KIND_BASE;
const NAT: u32 = RECORD_KIND_BASE + 1;
const INDEX: u32 = RECORD_KIND_BASE + 2;
const POSITION: u32 = RECORD_KIND_BASE + 3;
const PAIR: u32 = RECORD_KIND_BASE + 4;
const BYTES: u32 = RECORD_KIND_BASE + 5;
const LINK: u32 = RECORD_KIND_BASE + 6;
const OUTER_LINK: u32 = RECORD_KIND_BASE + 7;
const SIDES: u32 = RECORD_KIND_BASE + 8;
const LIST: u32 = VARIANT_KIND_BASE;
const ROWS: u32 = VARIANT_KIND_BASE + 1;
const SHAPE: u32 = VARIANT_KIND_BASE + 2;
const INT: u32 = 0;
const BOOL: u32 = 1;
const UNIT: u32 = 2;
const NUMBER: u32 = 3;
const STRING: u32 = 4;

/// Operations of the test set.
const ECHO: u32 = 0;
const PRESET: u32 = 1;
const OVERRUN: u32 = 2;
const SPIN: u32 = 3;
const LATE: u32 = 4;

thread_local! {
    static RESULT: RefCell<Option<Value>> = const { RefCell::new(None) };
    static SEEN: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
    static LIMITS: RefCell<Option<AdapterLimits>> = const { RefCell::new(None) };
    static ENTERED: Cell<bool> = const { Cell::new(false) };
    static CHECKPOINTS: Cell<u64> = const { Cell::new(0) };
    static TOKEN: RefCell<Option<Cancellation>> = const { RefCell::new(None) };
}

fn generous() -> AdapterLimits {
    AdapterLimits {
        input_bytes: 1 << 20,
        output_bytes: 1 << 20,
        value_nodes: 4096,
        value_depth: 16,
        work_units: 1024,
        checkpoint_work_gap: 1024,
        ..AdapterLimits::default()
    }
}

/// ECHO records its argument and returns it; PRESET returns the value the
/// test set; OVERRUN ignores a refused checkpoint and returns success; SPIN
/// checkpoints until stopped and cancels its task after the third; LATE
/// cancels its task and then returns success.
struct TestSet;
impl AdapterSet for TestSet {
    fn digest(&self) -> &'static str {
        DIGEST
    }
    fn limits(&self, adapter: u32, operation: u32) -> Option<AdapterLimits> {
        (adapter == 0 && operation <= LATE)
            .then(|| LIMITS.with(|limits| limits.borrow().unwrap_or_else(generous)))
    }
    fn call(
        &self,
        _adapter: u32,
        operation: u32,
        arguments: Vec<Value>,
        context: &mut CallContext<'_>,
    ) -> Result<Value, AdapterFault> {
        ENTERED.with(|entered| entered.set(true));
        let cancel = || TOKEN.with(|token| token.borrow().as_ref().unwrap().cancel());
        match operation {
            ECHO => {
                let value = arguments.first().cloned().unwrap_or(Value::Unit);
                SEEN.with(|seen| seen.borrow_mut().push(value.clone()));
                Ok(value)
            }
            PRESET => Ok(RESULT.with(|result| result.borrow_mut().take().unwrap())),
            OVERRUN => {
                let refused = context.checkpoint(context.limits().work_units + 1);
                assert!(refused.is_err());
                Ok(Value::Unit)
            }
            SPIN => loop {
                context.checkpoint(1)?;
                let count = CHECKPOINTS.with(|count| {
                    count.set(count.get() + 1);
                    count.get()
                });
                if count == 3 {
                    cancel();
                }
            },
            _ => {
                cancel();
                Ok(Value::Int(Integer::from_i64(1)))
            }
        }
    }
}
static SET: TestSet = TestSet;

fn schema(r: &mut Runtime, kind: u32, name: &str, fields: &[(&str, u32)]) {
    r.schema_begin(kind, fields.len()).unwrap();
    for ch in name.chars() {
        r.schema_name(kind, None, ch as u32).unwrap();
    }
    for (i, (name, ty)) in fields.iter().enumerate() {
        r.schema_field(kind, i, *ty).unwrap();
        for ch in name.chars() {
            r.schema_name(kind, Some(i), ch as u32).unwrap();
        }
    }
}
fn variant(r: &mut Runtime, kind: u32, name: &str, cases: &[(&str, u32)]) {
    r.variant_schema_begin(kind, cases.len()).unwrap();
    for ch in name.chars() {
        r.variant_schema_name(kind, None, ch as u32).unwrap();
    }
    for (i, (name, ty)) in cases.iter().enumerate() {
        r.variant_schema_case(kind, i, *ty).unwrap();
        for ch in name.chars() {
            r.variant_schema_name(kind, Some(i), ch as u32).unwrap();
        }
    }
}
fn role(r: &mut Runtime, kind: u32, role: u32, label: &str) {
    r.type_role(kind, role).unwrap();
    for ch in label.chars() {
        r.type_label(kind, ch as u32).unwrap();
    }
}

/// A runtime with every value-v1 representation, entered, with the test set
/// registered and the operation limits reset.
fn runtime(heap: usize, cancellation: Option<Cancellation>) -> Runtime {
    rava_runtime::adapters::register(&SET).unwrap();
    LIMITS.with(|limits| *limits.borrow_mut() = None);
    ENTERED.with(|entered| entered.set(false));
    SEEN.with(|seen| seen.borrow_mut().clear());
    let mut r = Runtime::with_heap_budget(Limits::default(), heap);
    schema(
        &mut r,
        READING,
        "Reading",
        &[("value", INT), ("label", STRING)],
    );
    schema(&mut r, NAT, "Nat", &[("value", INT)]);
    role(&mut r, NAT, 6, "Nat");
    schema(&mut r, INDEX, "Index", &[("value", NAT)]);
    role(&mut r, INDEX, 7, "Index");
    schema(&mut r, POSITION, "Position", &[("value", NAT)]);
    role(&mut r, POSITION, 8, "Position");
    schema(&mut r, PAIR, "Pair", &[("left", INT), ("right", STRING)]);
    role(&mut r, PAIR, 3, "Pair of Int and String");
    schema(&mut r, BYTES, "Bytes", &[("_storage", UNIT)]);
    role(&mut r, BYTES, 33, "Bytes");
    schema(&mut r, LINK, "Link", &[("left", INT), ("right", LIST)]);
    role(&mut r, LINK, 3, "Pair of Int and (List of Int)");
    variant(
        &mut r,
        LIST,
        "Sequence",
        &[("Empty", NO_PAYLOAD), ("Cons", LINK)],
    );
    role(&mut r, LIST, 4, "List of Int");
    schema(
        &mut r,
        OUTER_LINK,
        "Row",
        &[("left", LIST), ("right", ROWS)],
    );
    role(
        &mut r,
        OUTER_LINK,
        3,
        "Pair of (List of Int) and (List of (List of Int))",
    );
    variant(
        &mut r,
        ROWS,
        "Rows",
        &[("Empty", NO_PAYLOAD), ("Cons", OUTER_LINK)],
    );
    role(&mut r, ROWS, 4, "List of (List of Int)");
    schema(
        &mut r,
        SIDES,
        "Sides",
        &[("left", NUMBER), ("right", NUMBER)],
    );
    role(&mut r, SIDES, 3, "Pair of Number and Number");
    variant(
        &mut r,
        SHAPE,
        "Shape",
        &[
            ("Point", NO_PAYLOAD),
            ("Square", NUMBER),
            ("Rectangle", SIDES),
        ],
    );
    if let Some(cancellation) = cancellation {
        r.set_execution_cancellation(cancellation).unwrap();
    }
    r.enter().unwrap();
    r
}

fn product(r: &mut Runtime, kind: u32, values: &[(u64, u32)]) -> Handle {
    let handle = r.start_record(kind).unwrap();
    for (index, (value, ty)) in values.iter().enumerate() {
        r.record_set(handle, index, *value, *ty).unwrap();
    }
    r.seal_record(handle).unwrap()
}
fn int(r: &mut Runtime, value: BigInt) -> Handle {
    r.allocate(value).unwrap()
}
fn list(r: &mut Runtime, items: &[Handle], element: u32, link: u32, kind: u32) -> Handle {
    let mut tail = r.new_variant(kind, 0, 0, NO_PAYLOAD).unwrap();
    for item in items.iter().rev() {
        let cell = product(r, link, &[(*item, element), (tail, kind)]);
        tail = r.new_variant(kind, 1, cell, link).unwrap();
    }
    tail
}
fn ints(r: &mut Runtime, values: &[i64]) -> Handle {
    let items: Vec<_> = values.iter().map(|v| int(r, BigInt::from(*v))).collect();
    list(r, &items, INT, LINK, LIST)
}
fn sdk_int(value: i64) -> Value {
    Value::Int(Integer::from_i64(value))
}
fn sdk_ints(values: &[i64]) -> Value {
    Value::List(values.iter().map(|v| sdk_int(*v)).collect())
}
fn sdk_number(numerator: i64, denominator: u64) -> Value {
    Value::Number(
        Rational::new(Integer::from_i64(numerator), Natural::from_u64(denominator)).unwrap(),
    )
}
fn text(value: &str) -> Value {
    Value::String(value.into())
}

/// The value the adapter received for each call since the last look.
fn seen() -> Vec<Value> {
    SEEN.with(|seen| std::mem::take(&mut *seen.borrow_mut()))
}
fn preset(r: &mut Runtime, value: Value, kind: u32) -> Result<Handle, RuntimeError> {
    RESULT.with(|result| *result.borrow_mut() = Some(value));
    r.adapter_call(0, PRESET, &[], kind)
}
fn limits(limits: AdapterLimits) {
    LIMITS.with(|cell| *cell.borrow_mut() = Some(limits));
}
fn host_text(error: RuntimeError) -> String {
    match error {
        RuntimeError::Host(error) => error.to_string(),
        other => panic!("expected a host error, got {other:?}"),
    }
}

#[test]
fn values_cross_in_both_directions_unchanged() {
    let mut r = runtime(64 << 20, None);
    let huge = BigInt::from(1u8) << 200u32;
    let mut cases: Vec<(Handle, u32, Value)> = Vec::new();
    let zero = int(&mut r, BigInt::from(0));
    cases.push((zero, INT, Value::Int(Integer::zero())));
    let big = int(&mut r, huge.clone());
    let mut limbs = vec![0u32; 6];
    limbs.push(256);
    cases.push((
        big,
        INT,
        Value::Int(Integer::from_limbs(false, limbs).unwrap()),
    ));
    let negative = int(&mut r, -(BigInt::from(1u8) << 64u32));
    cases.push((
        negative,
        INT,
        Value::Int(Integer::from_limbs(true, vec![0, 0, 1]).unwrap()),
    ));
    cases.push((1, BOOL, Value::Bool(true)));
    cases.push((0, BOOL, Value::Bool(false)));
    cases.push((0, UNIT, Value::Unit));
    let exact = r
        .allocate_number(BigRational::new(BigInt::from(-3), BigInt::from(7)))
        .unwrap();
    cases.push((exact, NUMBER, sdk_number(-3, 7)));
    let empty = r.allocate_string(String::new()).unwrap();
    cases.push((empty, STRING, text("")));
    let unusual = r.allocate_string("Olá\0🙂".into()).unwrap();
    cases.push((unusual, STRING, text("Olá\0🙂")));
    let (five, label) = (
        int(&mut r, BigInt::from(5)),
        r.allocate_string("five".into()).unwrap(),
    );
    let reading = product(&mut r, READING, &[(five, INT), (label, STRING)]);
    cases.push((
        reading,
        READING,
        Value::Record(vec![sdk_int(5), text("five")]),
    ));
    let naught = int(&mut r, BigInt::from(0));
    let nat = product(&mut r, NAT, &[(naught, INT)]);
    cases.push((nat, NAT, sdk_int(0)));
    let seven = int(&mut r, BigInt::from(7));
    let seven = product(&mut r, NAT, &[(seven, INT)]);
    let index = product(&mut r, INDEX, &[(seven, NAT)]);
    cases.push((index, INDEX, sdk_int(7)));
    let one = int(&mut r, BigInt::from(1));
    let one = product(&mut r, NAT, &[(one, INT)]);
    let position = product(&mut r, POSITION, &[(one, NAT)]);
    cases.push((position, POSITION, sdk_int(1)));
    let (left, right) = (
        int(&mut r, BigInt::from(1)),
        r.allocate_string("a".into()).unwrap(),
    );
    let pair = product(&mut r, PAIR, &[(left, INT), (right, STRING)]);
    cases.push((pair, PAIR, Value::Tuple(vec![sdk_int(1), text("a")])));
    let nothing = ints(&mut r, &[]);
    cases.push((nothing, LIST, sdk_ints(&[])));
    let two = ints(&mut r, &[1, 2]);
    cases.push((two, LIST, sdk_ints(&[1, 2])));
    let (inner_empty, inner_three) = (ints(&mut r, &[]), ints(&mut r, &[3]));
    let rows = list(&mut r, &[inner_empty, inner_three], LIST, OUTER_LINK, ROWS);
    cases.push((rows, ROWS, Value::List(vec![sdk_ints(&[]), sdk_ints(&[3])])));
    let point = r.new_variant(SHAPE, 0, 0, NO_PAYLOAD).unwrap();
    cases.push((
        point,
        SHAPE,
        Value::Variant {
            case: 0,
            payload: None,
        },
    ));
    let side = r
        .allocate_number(BigRational::new(BigInt::from(3), BigInt::from(2)))
        .unwrap();
    let square = r.new_variant(SHAPE, 1, side, NUMBER).unwrap();
    cases.push((
        square,
        SHAPE,
        Value::Variant {
            case: 1,
            payload: Some(Box::new(sdk_number(3, 2))),
        },
    ));
    let width = r
        .allocate_number(BigRational::new(BigInt::from(5), BigInt::from(2)))
        .unwrap();
    let height = r
        .allocate_number(BigRational::from_integer(BigInt::from(4)))
        .unwrap();
    let sides = product(&mut r, SIDES, &[(width, NUMBER), (height, NUMBER)]);
    let rectangle = r.new_variant(SHAPE, 2, sides, SIDES).unwrap();
    cases.push((
        rectangle,
        SHAPE,
        Value::Variant {
            case: 2,
            payload: Some(Box::new(Value::Tuple(vec![
                sdk_number(5, 2),
                sdk_number(4, 1),
            ]))),
        },
    ));
    // Each value reaches the adapter in its exact SDK form, and what the
    // adapter returns is published as the same value: echoing the published
    // value shows the adapter the same SDK value again.
    for (handle, kind, expected) in cases {
        let back = r.adapter_call(0, ECHO, &[(handle, kind)], kind).unwrap();
        r.adapter_call(0, ECHO, &[(back, kind)], kind).unwrap();
        assert_eq!(seen(), [expected.clone(), expected], "kind {kind}");
    }
    // Bytes enter Rava only as values, so the adapter makes them first.
    for data in [vec![], vec![0, 255, 10, 0]] {
        let value = Value::Bytes(Bytes::new(data));
        let made = preset(&mut r, value.clone(), BYTES).unwrap();
        r.adapter_call(0, ECHO, &[(made, BYTES)], BYTES).unwrap();
        assert_eq!(seen(), [value]);
    }
}

#[test]
fn invalid_results_fault_before_publication_and_leave_nothing() {
    let mut r = runtime(64 << 20, None);
    let variant = |case, payload: Option<Value>| Value::Variant {
        case,
        payload: payload.map(Box::new),
    };
    let cases = [
        (NAT, sdk_int(-1), "natural"),
        (INDEX, sdk_int(-1), "natural"),
        (POSITION, sdk_int(0), "position"),
        (POSITION, sdk_int(-2), "position"),
        (SHAPE, variant(3, None), "variant-case"),
        (SHAPE, variant(0, Some(Value::Unit)), "variant-payload"),
        (SHAPE, variant(1, None), "variant-payload"),
        (SHAPE, variant(1, Some(text("1.5"))), "value-kind"),
        (READING, Value::Record(vec![sdk_int(5)]), "record-fields"),
        (
            READING,
            Value::Tuple(vec![sdk_int(5), text("five")]),
            "value-kind",
        ),
        (
            PAIR,
            Value::Record(vec![sdk_int(1), text("a")]),
            "value-kind",
        ),
        (
            PAIR,
            Value::Tuple(vec![text("a"), sdk_int(1)]),
            "value-kind",
        ),
        (PAIR, Value::Tuple(vec![sdk_int(1)]), "record-fields"),
        (
            STRING,
            Value::Bytes(Bytes::new(b"text".to_vec())),
            "value-kind",
        ),
        (BYTES, text("bytes"), "value-kind"),
        (BOOL, sdk_int(1), "value-kind"),
        (INT, Value::Callback(0), "value-kind"),
        (NUMBER, sdk_int(1), "value-kind"),
        (
            LIST,
            Value::List(vec![sdk_int(1), sdk_int(2), text("3")]),
            "value-kind",
        ),
        (
            ROWS,
            Value::List(vec![sdk_ints(&[1, 2]), Value::Tuple(vec![])]),
            "value-kind",
        ),
    ];
    let (live, charged) = (r.live_values(), r.charged_bytes());
    for (kind, value, check) in cases {
        let message = host_text(preset(&mut r, value.clone(), kind).unwrap_err());
        assert!(
            message.contains("broke its contract") && message.contains(&format!("({check})")),
            "{value:?} as {kind}: {message}"
        );
        // Values built before the invalid part are released, and so is the
        // call's reservation.
        assert_eq!(
            (r.live_values(), r.charged_bytes()),
            (live, charged),
            "{value:?}"
        );
    }
}

#[test]
fn limits_admit_their_maximum_and_refuse_one_more() {
    let mut r = runtime(64 << 20, None);
    limits(AdapterLimits {
        input_bytes: 64,
        output_bytes: 64,
        value_nodes: 5,
        value_depth: 2,
        ..generous()
    });
    // Input: a list and its four Ints are five values; five Ints are six.
    let four = ints(&mut r, &[1, 2, 3, 4]);
    r.adapter_call(0, ECHO, &[(four, LIST)], LIST).unwrap();
    let five = ints(&mut r, &[1, 2, 3, 4, 5]);
    let refused = host_text(r.adapter_call(0, ECHO, &[(five, LIST)], LIST).unwrap_err());
    assert!(
        refused.contains("needs 6 adapter value nodes; the host allows 5"),
        "{refused}"
    );
    // Depth: a list of one empty list is two deep; a list of [1] is three.
    let empty = ints(&mut r, &[]);
    let shallow = list(&mut r, &[empty], LIST, OUTER_LINK, ROWS);
    r.adapter_call(0, ECHO, &[(shallow, ROWS)], ROWS).unwrap();
    let one = ints(&mut r, &[1]);
    let deep = list(&mut r, &[one], LIST, OUTER_LINK, ROWS);
    let refused = host_text(r.adapter_call(0, ECHO, &[(deep, ROWS)], ROWS).unwrap_err());
    assert!(
        refused.contains("needs 3 adapter value depth; the host allows 2"),
        "{refused}"
    );
    // Bytes: a String costs eight bytes plus its UTF-8 bytes.
    let fits = r.allocate_string("x".repeat(56)).unwrap();
    r.adapter_call(0, ECHO, &[(fits, STRING)], STRING).unwrap();
    let over = r.allocate_string("x".repeat(57)).unwrap();
    let refused = host_text(
        r.adapter_call(0, ECHO, &[(over, STRING)], STRING)
            .unwrap_err(),
    );
    assert!(
        refused.contains("needs 65 adapter input bytes; the host allows 64"),
        "{refused}"
    );
    // Output limits apply to results the same way.
    seen();
    preset(&mut r, text(&"y".repeat(56)), STRING).unwrap();
    let refused = host_text(preset(&mut r, text(&"y".repeat(57)), STRING).unwrap_err());
    assert!(
        refused.contains("needs 65 adapter output bytes; the host allows 64"),
        "{refused}"
    );
    preset(&mut r, sdk_ints(&[1, 2, 3, 4]), LIST).unwrap();
    let refused = host_text(preset(&mut r, sdk_ints(&[1, 2, 3, 4, 5]), LIST).unwrap_err());
    assert!(
        refused.contains("needs 6 adapter value nodes; the host allows 5"),
        "{refused}"
    );
    // Bytes, Nat, Index and Position are one value each, as the SDK counts.
    limits(AdapterLimits {
        input_bytes: 64,
        output_bytes: 64,
        value_nodes: 1,
        value_depth: 1,
        ..generous()
    });
    let data = preset(&mut r, Value::Bytes(Bytes::new(vec![7; 56])), BYTES).unwrap();
    r.adapter_call(0, ECHO, &[(data, BYTES)], BYTES).unwrap();
    for kind in [NAT, INDEX, POSITION] {
        let made = preset(&mut r, sdk_int(9), kind).unwrap();
        r.adapter_call(0, ECHO, &[(made, kind)], kind).unwrap();
    }
    let refused =
        host_text(preset(&mut r, Value::Bytes(Bytes::new(vec![7; 57])), BYTES).unwrap_err());
    assert!(
        refused.contains("needs 65 adapter output bytes"),
        "{refused}"
    );
}

#[test]
fn reservations_charge_the_heap_before_entry_and_nested_calls_add_to_them() {
    let mut r = runtime(1 << 20, None);
    limits(AdapterLimits {
        output_bytes: 300 << 10,
        scratch_bytes: 300 << 10,
        foreign_bytes: 300 << 10,
        ..generous()
    });
    let value = int(&mut r, BigInt::from(41));
    let before = r.charged_bytes();
    let outer = r.adapter_prepare(0, ECHO, &[(value, INT)], vec![]).unwrap();
    // The Int's copy is eight bytes plus one limb.
    assert_eq!(r.charged_bytes(), before + 12 + (900 << 10));
    // A nested call reserves again without releasing the outer call, and
    // here the heap cannot hold both.
    let refused = r
        .adapter_prepare(0, ECHO, &[(value, INT)], vec![])
        .unwrap_err();
    assert!(
        refused.to_string().contains("managed value bytes"),
        "{refused}"
    );
    let published = r.adapter_publish(outer, Ok(sdk_int(42)), INT).unwrap();
    assert!(r.charged_bytes() < before + 1024);
    r.adapter_call(0, ECHO, &[(published, INT)], INT).unwrap();
    // An operation whose reservation cannot fit never runs.
    limits(AdapterLimits {
        output_bytes: 2 << 20,
        ..generous()
    });
    ENTERED.with(|entered| entered.set(false));
    let refused = r.adapter_call(0, ECHO, &[(value, INT)], INT).unwrap_err();
    assert!(
        refused.to_string().contains("managed value bytes"),
        "{refused}"
    );
    assert!(!ENTERED.with(Cell::get), "the adapter ran");
}

#[test]
fn a_latched_fault_discards_a_native_success() {
    let mut r = runtime(64 << 20, None);
    let live = r.live_values();
    let message = host_text(r.adapter_call(0, OVERRUN, &[], UNIT).unwrap_err());
    assert!(message.contains("adapter work units"), "{message}");
    assert_eq!(r.live_values(), live);
}

#[test]
fn cancellation_stops_a_call_before_entry_at_a_checkpoint_and_before_publication() {
    // Before entry: a cancelled task makes no call.
    let token = Cancellation::default();
    let mut r = runtime(64 << 20, Some(token.clone()));
    let value = int(&mut r, BigInt::from(1));
    token.cancel();
    assert_eq!(
        r.adapter_call(0, ECHO, &[(value, INT)], INT),
        Err(RuntimeError::TaskCancelled)
    );
    assert!(!ENTERED.with(Cell::get), "the adapter ran");
    // During work: the next checkpoint after the cancellation stops the call.
    let token = Cancellation::default();
    let mut r = runtime(64 << 20, Some(token.clone()));
    TOKEN.with(|cell| *cell.borrow_mut() = Some(token.clone()));
    CHECKPOINTS.with(|count| count.set(0));
    assert_eq!(
        r.adapter_call(0, SPIN, &[], INT),
        Err(RuntimeError::TaskCancelled)
    );
    assert_eq!(CHECKPOINTS.with(Cell::get), 3);
    // Before publication: a success returned after cancellation is not
    // published.
    let token = Cancellation::default();
    let mut r = runtime(64 << 20, Some(token.clone()));
    TOKEN.with(|cell| *cell.borrow_mut() = Some(token.clone()));
    let (live, charged) = (r.live_values(), r.charged_bytes());
    assert_eq!(
        r.adapter_call(0, LATE, &[], INT),
        Err(RuntimeError::TaskCancelled)
    );
    assert_eq!((r.live_values(), r.charged_bytes()), (live, charged));
}
