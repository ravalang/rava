use super::*;

#[test]
fn integers_are_canonical_and_never_truncate() {
    assert!(
        Integer::from_limbs(false, vec![1, 0]).is_none(),
        "high zero limb"
    );
    assert!(Integer::from_limbs(true, vec![]).is_none(), "negative zero");
    let big = Integer::from_limbs(false, vec![0, 0, 1]).unwrap();
    assert_eq!(big.bits(), 65);
    assert_eq!(big.to_i64(), None);
    assert_eq!(Integer::from_i64(i64::MIN).to_i64(), Some(i64::MIN));
    assert_eq!(Integer::from_i64(-5).to_u64(), None);
    assert_eq!(Integer::from_u64(u64::MAX).to_u64(), Some(u64::MAX));
    assert!(Integer::from_i64(-3) < Integer::from_i64(2));
    assert!(Integer::from_i64(-3) < Integer::from_i64(-2));
    assert_eq!(Integer::zero(), Integer::from_i64(0));
}

#[test]
fn naturals_positions_and_rationals_check_their_ranges() {
    assert!(Natural::new(Integer::from_i64(-1)).is_none());
    assert!(Position::new(Natural::from_u64(0)).is_none());
    assert!(Position::new(Natural::from_u64(1)).is_some());
    let two = Natural::from_u64(2);
    assert!(Rational::new(Integer::from_i64(1), two.clone()).is_some());
    assert!(
        Rational::new(Integer::from_i64(2), Natural::from_u64(4)).is_none(),
        "not lowest terms"
    );
    assert!(
        Rational::new(Integer::from_i64(1), Natural::from_u64(0)).is_none(),
        "zero denominator"
    );
    assert!(Rational::new(Integer::from_i64(-3), Natural::from_u64(7)).is_some());
    assert!(Rational::new(Integer::zero(), Natural::from_u64(1)).is_some());
    assert!(Rational::new(Integer::zero(), two).is_none(), "zero is 0/1");
    let large = Integer::from_limbs(false, vec![0, 1]).unwrap(); // 2^32
    assert!(Rational::new(large, Natural::from_u64(3)).is_some());
}

#[test]
fn values_count_nodes_depth_and_copied_bytes() {
    let value = Value::Record(vec![
        Value::String("café".into()),
        Value::List(vec![
            Value::Int(Integer::from_i64(1)),
            Value::Int(Integer::from_i64(2)),
        ]),
        Value::Variant {
            case: 1,
            payload: Some(Box::new(Value::Unit)),
        },
    ]);
    assert_eq!(value.nodes(), 7);
    assert_eq!(value.depth(), 3);
    assert_eq!(value.copied_bytes(), 7 * 8 + 5 + 4 + 4);
    assert_eq!(
        Vec::<String>::from_value(Value::List(vec![])).unwrap(),
        Vec::<String>::new()
    );
    assert!(String::from_value(Value::Bytes(Bytes::new(vec![1]))).is_err());
}

struct Recorder {
    calls: Vec<(u32, usize)>,
    cancelled: bool,
    fail: bool,
}
impl CallbackInvoker for Recorder {
    fn invoke(
        &mut self,
        slot: u32,
        _depth: u64,
        arguments: Vec<Value>,
    ) -> Result<Value, AdapterFault> {
        self.calls.push((slot, arguments.len()));
        if self.fail {
            Err(AdapterFault::implementation("callback-fault"))
        } else {
            Ok(Value::Bool(true))
        }
    }
    fn cancelled(&self) -> bool {
        self.cancelled
    }
}
fn limits() -> Limits {
    Limits {
        work_units: 10,
        checkpoint_work_gap: 4,
        scratch_bytes: 100,
        callback_calls: 2,
        callback_depth: 1,
        ..Limits::default()
    }
}

#[test]
fn checkpoints_and_scratch_stay_within_the_operation_limits() {
    let mut context = CallContext::new(limits(), 1, None);
    context.checkpoint(4).unwrap();
    assert_eq!(context.remaining_work(), 6);
    assert_eq!(
        context.checkpoint(5),
        Err(AdapterFault::implementation("checkpoint-gap"))
    );
    // The fault is latched: every later action returns it.
    assert_eq!(
        context.reserve_scratch(1),
        Err(AdapterFault::implementation("checkpoint-gap"))
    );
    let mut context = CallContext::new(limits(), 1, None);
    context.reserve_scratch(100).unwrap();
    assert!(matches!(
        context.reserve_scratch(1),
        Err(AdapterFault::Budget {
            resource: Resource::ScratchBytes,
            ..
        })
    ));
    let mut context = CallContext::new(limits(), 1, None);
    for _ in 0..2 {
        context.checkpoint(4).unwrap();
    }
    assert!(matches!(
        context.checkpoint(4),
        Err(AdapterFault::Budget {
            resource: Resource::WorkUnits,
            ..
        })
    ));
}

#[test]
fn callbacks_check_generation_count_and_cancellation() {
    let mut recorder = Recorder {
        calls: vec![],
        cancelled: false,
        fail: false,
    };
    {
        let mut context = CallContext::new(limits(), 7, Some(&mut recorder));
        let callback: Callback<'_, bool> = Callback::bind(0, &context);
        assert!(callback.invoke(&mut context, vec![Value::Unit]).unwrap());
        assert!(callback.invoke(&mut context, vec![]).unwrap());
        assert!(matches!(
            callback.invoke(&mut context, vec![]),
            Err(AdapterFault::Budget {
                resource: Resource::CallbackCalls,
                ..
            })
        ));
    }
    assert_eq!(recorder.calls, [(0, 1), (0, 0)]);
    // A callback from another call generation is refused.
    let mut other = Recorder {
        calls: vec![],
        cancelled: false,
        fail: false,
    };
    let first = CallContext::new(limits(), 1, None);
    let stale: Callback<'_, bool> = Callback::bind(0, &first);
    let mut second = CallContext::new(limits(), 2, Some(&mut other));
    assert_eq!(
        stale.invoke(&mut second, vec![]),
        Err(AdapterFault::implementation("stale-callback"))
    );
    // A callback fault is terminal for the call.
    let mut failing = Recorder {
        calls: vec![],
        cancelled: false,
        fail: true,
    };
    let mut context = CallContext::new(limits(), 3, Some(&mut failing));
    let callback: Callback<'_, bool> = Callback::bind(0, &context);
    assert!(callback.invoke(&mut context, vec![]).is_err());
    assert_eq!(
        context.checkpoint(1),
        Err(AdapterFault::implementation("callback-fault"))
    );
    // Cancellation is observed at a checkpoint.
    let mut cancelled = Recorder {
        calls: vec![],
        cancelled: true,
        fail: false,
    };
    let mut context = CallContext::new(limits(), 4, Some(&mut cancelled));
    assert_eq!(context.checkpoint(1), Err(AdapterFault::Cancelled));
}

#[test]
fn a_call_made_inside_a_callback_starts_at_its_depth() {
    // Design 61 section 5: depth limits apply across nested calls. A call made
    // from a callback at depth 1 may not run a callback of its own when its
    // operation allows depth 1.
    let mut recorder = Recorder {
        calls: vec![],
        cancelled: false,
        fail: false,
    };
    {
        let mut outer = CallContext::new(limits(), 8, Some(&mut recorder));
        let callback: Callback<'_, bool> = Callback::bind(0, &outer);
        assert!(callback.invoke(&mut outer, vec![]).unwrap());
    }
    assert_eq!(recorder.calls, [(0, 0)]);
    let mut nested = Recorder {
        calls: vec![],
        cancelled: false,
        fail: false,
    };
    {
        let mut inner = CallContext::new(limits(), 9, Some(&mut nested)).with_callback_depth(1);
        let callback: Callback<'_, bool> = Callback::bind(0, &inner);
        assert_eq!(
            callback.invoke(&mut inner, vec![]),
            Err(AdapterFault::Budget {
                resource: Resource::CallbackDepth,
                maximum: 1,
                observed: 2,
            })
        );
    }
    assert!(nested.calls.is_empty(), "no callback body ran");
}

#[test]
fn zero_budgets_saturating_debits_and_latched_faults_settle_the_call() {
    // A zero work budget allows a zero-unit checkpoint and no work.
    let mut context = CallContext::new(Limits::default(), 1, None);
    context.checkpoint(0).unwrap();
    assert_eq!(
        context.checkpoint(1),
        Err(AdapterFault::Budget {
            resource: Resource::WorkUnits,
            maximum: 0,
            observed: 1,
        })
    );
    // A debit that would overflow saturates and is refused; it never wraps.
    let mut context = CallContext::new(limits(), 1, None);
    context.checkpoint(4).unwrap();
    let overflow = AdapterFault::Budget {
        resource: Resource::WorkUnits,
        maximum: 10,
        observed: u64::MAX,
    };
    assert_eq!(context.checkpoint(u64::MAX), Err(overflow.clone()));
    // The latched fault is the call's result, whatever the adapter returns.
    assert_eq!(context.settle(Ok(Value::Unit)), Err(overflow.clone()));
    assert_eq!(
        context.settle(Err(AdapterFault::invalid("record"))),
        Err(overflow)
    );
    let context = CallContext::new(limits(), 1, None);
    assert_eq!(context.settle(Ok(Value::Unit)), Ok(Value::Unit));
    // Zero scratch allows an empty reservation and nothing more.
    let mut context = CallContext::new(Limits::default(), 1, None);
    context.reserve_scratch(0).unwrap();
    assert!(context.reserve_scratch(1).is_err());
}

#[test]
fn a_forwarding_runtime_sees_the_generation_and_cancellation() {
    let mut cancelled = Recorder {
        calls: vec![],
        cancelled: true,
        fail: false,
    };
    let context = CallContext::new(limits(), 12, Some(&mut cancelled));
    assert_eq!(context.generation(), 12);
    assert!(context.cancelled());
    assert!(!CallContext::new(limits(), 13, None).cancelled());
}

/// One framed message body, as `wire::read_message` reads it.
fn decoded(body: &[u8]) -> Result<Option<wire::Message>, String> {
    let mut frame = (body.len() as u32).to_le_bytes().to_vec();
    frame.extend_from_slice(body);
    wire::read_message(&mut frame.as_slice()).map_err(|error| error.to_string())
}

#[test]
fn the_runner_protocol_carries_every_message_unchanged() {
    let value = Value::Record(vec![
        Value::Unit,
        Value::Bool(true),
        Value::Int(Integer::from_limbs(true, vec![0, 0, 1]).unwrap()),
        Value::Number(Rational::new(Integer::from_i64(-3), Natural::from_u64(7)).unwrap()),
        Value::String("Olá\0🙂".into()),
        Value::Bytes(Bytes::new(vec![0, 255])),
        Value::List(vec![]),
        Value::Tuple(vec![Value::Int(Integer::zero())]),
        Value::Variant {
            case: 2,
            payload: Some(Box::new(Value::Unit)),
        },
        Value::Variant {
            case: 0,
            payload: None,
        },
        Value::Callback(1),
    ]);
    let messages = [
        wire::Message::Hello {
            digest: "d".repeat(64),
            qualification: true,
        },
        wire::Message::Ready {
            digest: "d".repeat(64),
            limits: vec![vec![limits(), Limits::default()]],
        },
        wire::Message::Refused {
            digest: "e".repeat(64),
        },
        wire::Message::Call {
            adapter: 1,
            operation: 2,
            generation: 3,
            cancelled: true,
            arguments: vec![value.clone()],
        },
        wire::Message::Callback {
            slot: 0,
            arguments: vec![value.clone()],
        },
        wire::Message::CallbackResult {
            cancelled: false,
            result: Err(AdapterFault::Cancelled),
        },
        wire::Message::Result { result: Ok(value) },
        wire::Message::Result {
            result: Err(AdapterFault::Budget {
                resource: Resource::CallbackDepth,
                maximum: 1,
                observed: 2,
            }),
        },
        wire::Message::Result {
            result: Err(AdapterFault::invalid("variant-case")),
        },
    ];
    for message in messages {
        let mut frame = Vec::new();
        wire::write_message(&mut frame, &message).unwrap();
        assert_eq!(
            wire::read_message(&mut frame.as_slice()).unwrap(),
            Some(message)
        );
    }
    assert_eq!(wire::read_message(&mut [].as_slice()).unwrap(), None);
}

#[test]
fn the_runner_protocol_refuses_malformed_values_and_frames() {
    // Each body is a Result message (6), success (0), then a value.
    let cases: [(&[u8], &str); 9] = [
        (
            &[6, 0, 2, 0, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0],
            "integer is not canonical",
        ),
        (&[6, 0, 2, 1, 0, 0, 0, 0], "integer is not canonical"),
        (
            &[6, 0, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0],
            "rational is not canonical",
        ),
        (
            &[
                6, 0, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 0, 3, 0, 0, 0,
            ],
            "denominator is negative",
        ),
        (
            &[
                6, 0, 3, 0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 1, 0, 0, 0, 4, 0, 0, 0,
            ],
            "rational is not canonical",
        ),
        (&[6, 0, 4, 2, 0, 0, 0, 0xff, 0xfe], "text is not UTF-8"),
        (&[6, 0, 11], "unknown value tag"),
        (&[6, 0, 6, 0xe8, 3, 0, 0], "count exceeds the frame"),
        (&[6, 0, 0, 9], "frame has trailing bytes"),
    ];
    for (body, expected) in cases {
        let error = decoded(body).unwrap_err();
        assert!(error.contains(expected), "{body:?}: {error}");
    }
    // Values nest no deeper than MAX_VALUE_DEPTH in either direction.
    let mut deep = vec![6, 0];
    for _ in 0..=wire::MAX_VALUE_DEPTH + 1 {
        deep.extend_from_slice(&[9, 0, 0, 0, 0, 1]);
    }
    deep.push(0);
    assert!(decoded(&deep).unwrap_err().contains("depth limit"));
    let mut value = Value::Unit;
    for _ in 0..=wire::MAX_VALUE_DEPTH + 1 {
        value = Value::List(vec![value]);
    }
    let message = wire::Message::Result { result: Ok(value) };
    assert!(wire::write_message(&mut Vec::new(), &message).is_err());
    // A frame longer than the limit is refused before its body is read.
    let length = (wire::MAX_FRAME_BYTES as u32 + 1).to_le_bytes();
    let error = wire::read_message(&mut length.as_slice()).unwrap_err();
    assert!(
        error.to_string().contains("frame exceeds its limit"),
        "{error}"
    );
    // A fault's check crosses only as an SDK-registered name.
    let mut body = vec![6, 1, 2, 7, 0, 0, 0];
    body.extend_from_slice(b"made up");
    assert_eq!(
        decoded(&body).unwrap(),
        Some(wire::Message::Result {
            result: Err(AdapterFault::invalid("unregistered-check"))
        })
    );
}

/// Design 61 N07 for the SDK's own representations: each converts to its
/// owned value and back unchanged, and a value of another kind is refused.
#[test]
fn representations_round_trip_through_owned_values() {
    fn round<T: Representable + Clone + std::fmt::Debug + PartialEq>(value: T) {
        assert_eq!(T::from_value(value.clone().into_value()).unwrap(), value);
    }
    round(());
    round(true);
    round(String::new());
    round(String::from("Olá\0🙂"));
    round(Bytes::new(vec![0, 255, 0]));
    round(Integer::from_limbs(true, vec![0, 0, 1]).unwrap());
    round(Natural::from_u64(0));
    round(Index::new(Natural::from_u64(u64::MAX)));
    round(Position::new(Natural::from_u64(1)).unwrap());
    round(Rational::new(Integer::from_i64(-3), Natural::from_u64(7)).unwrap());
    round(Vec::<Vec<Integer>>::new());
    round(vec![
        vec![],
        vec![Integer::from_i64(1), Integer::from_i64(-2)],
    ]);
    round((Integer::from_i64(7), String::from("a")));
    assert_eq!(
        (Integer::from_i64(7), String::from("a")).into_value(),
        Value::Tuple(vec![
            Value::Int(Integer::from_i64(7)),
            Value::String("a".into())
        ])
    );
    for (value, refused) in [
        (
            Value::Int(Integer::from_i64(-1)),
            Natural::from_value(Value::Int(Integer::from_i64(-1))).err(),
        ),
        (
            Value::Int(Integer::zero()),
            Position::from_value(Value::Int(Integer::zero())).err(),
        ),
        (
            Value::Unit,
            <(Integer, String)>::from_value(Value::Unit).err(),
        ),
        (
            Value::Tuple(vec![Value::Unit]),
            <(Integer, String)>::from_value(Value::Tuple(vec![Value::Unit])).err(),
        ),
        (Value::Bool(true), <()>::from_value(Value::Bool(true)).err()),
        (Value::Unit, Vec::<Integer>::from_value(Value::Unit).err()),
    ] {
        assert!(refused.is_some(), "{value:?} was accepted");
    }
}
