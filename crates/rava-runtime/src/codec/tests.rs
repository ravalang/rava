//! Kernel fixtures register the exact standard declaration identities and layouts.
//! Admission tests also corrupt those inputs to exercise the native boundary.
use super::*;

struct Fixture {
    runtime: Runtime,
    record: u32,
    variant: u32,
    node: u32,
    tree: u32,
    json: u32,
    nodes: u32,
    dictionary: u32,
    entry: u32,
    entries: u32,
    finite: u32,
    nat: u32,
    limits: u32,
    result: u32,
    optional_integer: u32,
}

impl Fixture {
    fn nominal(&mut self, kind: u32, name: &str, arguments: Vec<u32>, variant: bool) {
        use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind};
        if let Some((domain, declaration)) = name.rsplit_once('.') {
            self.runtime
                .type_nominal(
                    kind,
                    rava_core::NominalIdentity {
                        declaration: SymbolKey {
                            module: ModuleIdentity::Standard {
                                bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                                domain: domain.into(),
                            },
                            kind: if variant {
                                SymbolKind::Variant
                            } else {
                                SymbolKind::Record
                            },
                            name: vec![declaration.into()],
                        },
                        arguments,
                        public: true,
                    },
                )
                .unwrap();
        }
    }
    fn record(&mut self, name: &str, role: u32, fields: &[(&str, u32)]) -> u32 {
        let kind = self.record;
        self.record += 1;
        self.runtime.schema_begin(kind, fields.len()).unwrap();
        let display = if name == "Pair" {
            format!("Pair{kind}")
        } else {
            name.into()
        };
        for ch in display.chars() {
            self.runtime.schema_name(kind, None, ch as u32).unwrap();
        }
        for (index, (name, ty)) in fields.iter().enumerate() {
            self.runtime.schema_field(kind, index, *ty).unwrap();
            for ch in name.chars() {
                self.runtime
                    .schema_name(kind, Some(index), ch as u32)
                    .unwrap();
            }
        }
        self.runtime.type_role(kind, role).unwrap();
        for ch in name.chars() {
            self.runtime.type_label(kind, ch as u32).unwrap();
        }
        let arguments = if name == "Rava.Failure.Failure" {
            fields.iter().map(|(_, kind)| *kind).collect()
        } else {
            vec![]
        };
        self.nominal(kind, name, arguments, false);
        kind
    }
    fn variant_at(&mut self, kind: u32, name: &str, role: u32, cases: &[(&str, u32)]) {
        let display = if name == "List" {
            format!("List{kind}")
        } else {
            name.into()
        };
        for ch in display.chars() {
            self.runtime
                .variant_schema_name(kind, None, ch as u32)
                .unwrap();
        }
        for (index, (name, ty)) in cases.iter().enumerate() {
            self.runtime.variant_schema_case(kind, index, *ty).unwrap();
            for ch in name.chars() {
                self.runtime
                    .variant_schema_name(kind, Some(index), ch as u32)
                    .unwrap();
            }
        }
        self.runtime.type_role(kind, role).unwrap();
        for ch in name.chars() {
            self.runtime.type_label(kind, ch as u32).unwrap();
        }
        self.nominal(kind, name, vec![], true);
    }
    fn variant(&mut self, name: &str, role: u32, cases: &[(&str, u32)]) -> u32 {
        let kind = self.variant;
        self.variant += 1;
        self.runtime
            .variant_schema_begin(kind, cases.len())
            .unwrap();
        self.variant_at(kind, name, role, cases);
        kind
    }
    fn list(&mut self, element: u32) -> u32 {
        let kind = self.variant;
        self.variant += 1;
        self.runtime.variant_schema_begin(kind, 2).unwrap();
        let link = self.record("Pair", 3, &[("left", element), ("right", kind)]);
        self.variant_at(kind, "List", 4, &[("Empty", NO_PAYLOAD), ("Cons", link)]);
        kind
    }
    fn new() -> Self {
        let mut f = Self {
            runtime: Runtime::with_heap_budget(
                Limits {
                    values: 100_000,
                    frames: 8,
                    bits: 65_536,
                    steps: None,
                },
                64 * 1024 * 1024,
            ),
            record: RECORD_KIND_BASE,
            variant: VARIANT_KIND_BASE,
            node: VARIANT_KIND_BASE,
            tree: 0,
            json: 0,
            nodes: 0,
            dictionary: 0,
            entry: 0,
            entries: 0,
            finite: 0,
            nat: 0,
            limits: 0,
            result: 0,
            optional_integer: 0,
        };
        f.variant += 1;
        f.runtime.variant_schema_begin(f.node, 6).unwrap();
        f.nodes = f.list(f.node);
        f.entry = f.record("Pair", 3, &[("left", 4), ("right", f.node)]);
        f.entries = f.list(f.entry);
        f.dictionary = f.record("Dictionary", 10, &[("entries", f.entries)]);
        f.finite = f.record("FiniteDecimal", 20, &[("value", 3)]);
        f.variant_at(
            f.node,
            "DataNode",
            18,
            &[
                ("NullNode", NO_PAYLOAD),
                ("BoolNode", 1),
                ("NumberNode", f.finite),
                ("StringNode", 4),
                ("ListNode", f.nodes),
                ("ObjectNode", f.dictionary),
            ],
        );
        f.tree = f.record("DataTree", 19, &[("root", f.node)]);
        f.json = f.record("Json", 36, &[("root", f.node)]);
        f.nat = f.record("Nat", 6, &[("value", 0)]);
        let index = f.record("Index", 7, &[("value", f.nat)]);
        let segment = f.variant(
            "Rava.Codec.CodecPathSegment",
            0,
            &[("Field", 4), ("Element", index)],
        );
        let path = f.list(segment);
        let context = f.record("Rava.Codec.CodecContext", 0, &[("path", path)]);
        let kind = f.variant(
            "Rava.Codec.NodeKind",
            0,
            &[
                ("Null", NO_PAYLOAD),
                ("Boolean", NO_PAYLOAD),
                ("Number", NO_PAYLOAD),
                ("String", NO_PAYLOAD),
                ("List", NO_PAYLOAD),
                ("Object", NO_PAYLOAD),
            ],
        );
        let mismatch = f.record(
            "Rava.Codec.NodeMismatch",
            0,
            &[("expected", kind), ("actual", kind)],
        );
        let duplicate = f.record("DuplicateKey", 17, &[("key", 4)]);
        let boundary = f.variant(
            "Rava.Codec.TreeLimitKind",
            0,
            &[
                ("Nodes", NO_PAYLOAD),
                ("Depth", NO_PAYLOAD),
                ("StringBytes", NO_PAYLOAD),
                ("NumberBits", NO_PAYLOAD),
            ],
        );
        let limit = f.record(
            "Rava.Codec.TreeLimit",
            0,
            &[("kind", boundary), ("maximum", f.nat), ("observed", f.nat)],
        );
        let issue = f.variant(
            "Rava.Codec.FieldIssue",
            0,
            &[
                ("Required", NO_PAYLOAD),
                ("NullDisallowed", NO_PAYLOAD),
                ("UnknownField", NO_PAYLOAD),
                ("WrongKind", mismatch),
                ("DuplicateFields", duplicate),
                ("FractionalNumber", NO_PAYLOAD),
                ("NegativeNumber", NO_PAYLOAD),
                ("LimitExceeded", limit),
            ],
        );
        let failure = f.record(
            "Rava.Failure.Failure",
            0,
            &[("reason", issue), ("context", context)],
        );
        f.result = f.variant("Outcome", 2, &[("Perfect", 2), ("Imperfect", failure)]);
        f.limits = f.record(
            "Rava.Codec.TreeLimits",
            0,
            &[
                ("maximum_nodes", f.nat),
                ("maximum_depth", f.nat),
                ("maximum_string_bytes", f.nat),
                ("maximum_number_bits", f.nat),
            ],
        );
        f.optional_integer = f.variant("Option", 1, &[("Present", 0), ("Absent", NO_PAYLOAD)]);
        f.runtime.enter().unwrap();
        f
    }
    fn null(&mut self) -> u64 {
        self.runtime
            .new_variant(self.node, 0, 0, NO_PAYLOAD)
            .unwrap()
    }
    fn string(&mut self, value: &str) -> u64 {
        let value = self.runtime.allocate_string(value.into()).unwrap();
        self.runtime.tagged(self.node, 3, value).unwrap()
    }
    fn number(&mut self, numerator: i64, denominator: i64) -> u64 {
        let number = self
            .runtime
            .allocate_number(BigRational::new(numerator.into(), denominator.into()))
            .unwrap();
        let decimal = self.runtime.build_record(self.finite, &[number]).unwrap();
        self.runtime.tagged(self.node, 2, decimal).unwrap()
    }
    fn list_value(&mut self, values: &[u64]) -> u64 {
        let values = self.runtime.build_list(self.nodes, values).unwrap();
        self.runtime.tagged(self.node, 4, values).unwrap()
    }
    fn object(&mut self, values: &[(&str, u64)]) -> u64 {
        let mut entries = vec![];
        for (key, value) in values {
            let key = self.runtime.allocate_string((*key).into()).unwrap();
            entries.push(
                self.runtime
                    .build_record(self.entry, &[key, *value])
                    .unwrap(),
            );
        }
        let entries = self.runtime.build_list(self.entries, &entries).unwrap();
        let object = self
            .runtime
            .build_record(self.dictionary, &[entries])
            .unwrap();
        self.runtime.tagged(self.node, 5, object).unwrap()
    }
    fn check(&mut self, node: u64, maxima: [usize; 4]) -> Result<u64, RuntimeError> {
        let tree = self.runtime.build_record(self.tree, &[node]).unwrap();
        let values = maxima
            .into_iter()
            .map(|n| self.runtime.natural(self.nat, n).unwrap())
            .collect::<Vec<_>>();
        let limits = self.runtime.build_record(self.limits, &values).unwrap();
        self.runtime.collection_transaction(|r| {
            r.codec_operation(
                137,
                &[(tree, self.tree), (limits, self.limits)],
                self.result,
            )
        })
    }
    fn assert_limit(
        &mut self,
        result: u64,
        boundary: usize,
        maximum: usize,
        observed: usize,
        path: &[&str],
    ) {
        let r = &mut self.runtime;
        let failure_kind = r.payload_kind(self.result, 1).unwrap();
        let failure = r
            .variant_payload(result, self.result, 1, failure_kind)
            .unwrap();
        let issue_kind = r.field_kind(failure_kind, 0).unwrap();
        let issue = r.rf(failure, failure_kind, 0).unwrap();
        let limit_kind = r.payload_kind(issue_kind, 7).unwrap();
        let limit = r.variant_payload(issue, issue_kind, 7, limit_kind).unwrap();
        let boundary_kind = r.field_kind(limit_kind, 0).unwrap();
        assert_eq!(
            r.variant(r.rf(limit, limit_kind, 0).unwrap(), boundary_kind)
                .unwrap()
                .case,
            boundary
        );
        for (field, expected) in [(1, maximum), (2, observed)] {
            let n = r.rf(limit, limit_kind, field).unwrap();
            assert_eq!(
                r.get(r.rf(n, self.nat, 0).unwrap()).unwrap(),
                &BigInt::from(expected)
            );
        }
        let context_kind = r.field_kind(failure_kind, 1).unwrap();
        let context = r.rf(failure, failure_kind, 1).unwrap();
        let list_kind = r.field_kind(context_kind, 0).unwrap();
        let segment_kind = r.list_shape(list_kind).unwrap().1;
        let list = r.rf(context, context_kind, 0).unwrap();
        let segments = r.list_values(list, list_kind).unwrap();
        let actual = segments
            .into_iter()
            .map(|segment| {
                let case = r.variant(segment, segment_kind).unwrap().case;
                let payload_kind = r.payload_kind(segment_kind, case).unwrap();
                let payload = r
                    .variant_payload(segment, segment_kind, case, payload_kind)
                    .unwrap();
                if case == 0 {
                    format!("field:{}", r.get_string(payload).unwrap())
                } else {
                    let nat = r.rf(payload, payload_kind, 0).unwrap();
                    format!("index:{}", r.get(r.rf(nat, self.nat, 0).unwrap()).unwrap())
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, path);
    }
    fn assert_passed(&self, result: u64) {
        assert_eq!(self.runtime.variant(result, self.result).unwrap().case, 0);
    }
}

#[test]
fn all_zero_exact_and_one_over_admission_boundaries() {
    let mut f = Fixture::new();
    let null = f.null();
    let result = f.check(null, [0, 0, 0, 0]).unwrap();
    f.assert_limit(result, 0, 0, 1, &[]);
    let result = f.check(null, [1, 0, 0, 0]).unwrap();
    f.assert_passed(result);
    let child = f.list_value(&[null]);
    let result = f.check(child, [1, 0, 0, 0]).unwrap();
    f.assert_limit(result, 0, 1, 2, &["index:0"]);
    let result = f.check(child, [2, 0, 0, 0]).unwrap();
    f.assert_limit(result, 1, 0, 1, &["index:0"]);
    let result = f.check(child, [2, 1, 0, 0]).unwrap();
    f.assert_passed(result);
    let string = f.string("é");
    for maximum in [0, 1] {
        let result = f.check(string, [1, 0, maximum, 0]).unwrap();
        f.assert_limit(result, 2, maximum, 2, &[]);
    }
    let result = f.check(string, [1, 0, 2, 0]).unwrap();
    f.assert_passed(result);
    let zero = f.number(0, 1);
    let result = f.check(zero, [1, 0, 0, 0]).unwrap();
    f.assert_limit(result, 3, 0, 1, &[]);
    let result = f.check(zero, [1, 0, 0, 1]).unwrap();
    f.assert_passed(result);
    let normalized = f.number(-10, 20); // numerator magnitude 1 bit + denominator 2 bits.
    let result = f.check(normalized, [1, 0, 0, 2]).unwrap();
    f.assert_limit(result, 3, 2, 3, &[]);
    let result = f.check(normalized, [1, 0, 0, 3]).unwrap();
    f.assert_passed(result);
}

#[test]
fn scalar_order_keys_charge_at_child_and_stop_before_its_content() {
    let mut f = Fixture::new();
    let first = f.string("long child contents");
    let later = f.string("unvisited");
    let object = f.object(&[("z", later), ("a.b", first)]);
    let result = f.check(object, [1, 0, 0, 0]).unwrap();
    f.assert_limit(result, 0, 1, 2, &["field:a.b"]);
    let result = f.check(object, [2, 0, 0, 0]).unwrap();
    f.assert_limit(result, 1, 0, 1, &["field:a.b"]);
    let result = f.check(object, [2, 1, 2, 0]).unwrap();
    f.assert_limit(result, 2, 2, 3, &["field:a.b"]);
    let result = f.check(object, [2, 1, 3, 0]).unwrap();
    f.assert_limit(result, 2, 3, 22, &["field:a.b"]);
}

#[test]
fn shared_occurrences_count_and_deep_public_trees_have_no_json_depth_limit() {
    let mut f = Fixture::new();
    let null = f.null();
    let shared = f.list_value(&[null, null]);
    let result = f.check(shared, [2, 1, 0, 0]).unwrap();
    f.assert_limit(result, 0, 2, 3, &["index:1"]);
    let mut deep = null;
    for _ in 0..256 {
        deep = f.list_value(&[deep]);
    }
    let result = f.check(deep, [257, 256, 0, 0]).unwrap();
    f.assert_passed(result);
}

#[test]
fn huge_caller_bounds_are_compared_exactly_and_fault_rolls_back_output() {
    let mut f = Fixture::new();
    let null = f.null();
    let tree = f.runtime.build_record(f.tree, &[null]).unwrap();
    let huge = f
        .runtime
        .wrapped_int(f.nat, BigInt::from(1u8) << 512)
        .unwrap();
    let limits = f.runtime.build_record(f.limits, &[huge; 4]).unwrap();
    let result = f
        .runtime
        .collection_transaction(|r| {
            r.codec_check_limits((tree, f.tree), (limits, f.limits), f.result)
        })
        .unwrap();
    f.assert_passed(result);
    let zero = f.runtime.natural(f.nat, 0).unwrap();
    let limits = f.runtime.build_record(f.limits, &[zero; 4]).unwrap();
    let before = f.runtime.live_values();
    f.runtime.limits.values = before + 2;
    assert!(
        f.runtime
            .collection_transaction(|r| r.codec_check_limits(
                (tree, f.tree),
                (limits, f.limits),
                f.result
            ))
            .is_err()
    );
    assert_eq!(f.runtime.live_values(), before);
    assert_eq!(f.runtime.variant(null, f.node).unwrap().case, 0);
}

#[test]
fn prefix_cost_and_complete_cost_follow_visited_occurrences() {
    let mut costs = vec![];
    for length in [32, 64, 128] {
        let mut f = Fixture::new();
        let null = f.null();
        let list = f.list_value(&vec![null; length]);
        let tree = f.runtime.build_record(f.tree, &[list]).unwrap();
        let n = f.runtime.natural(f.nat, length + 1).unwrap();
        let d = f.runtime.natural(f.nat, 1).unwrap();
        let zero = f.runtime.natural(f.nat, 0).unwrap();
        let limits = f
            .runtime
            .build_record(f.limits, &[n, d, zero, zero])
            .unwrap();
        let before = f.runtime.steps;
        let result = f
            .runtime
            .collection_transaction(|r| {
                r.codec_check_limits((tree, f.tree), (limits, f.limits), f.result)
            })
            .unwrap();
        f.assert_passed(result);
        costs.push(f.runtime.steps - before);
    }
    assert!(
        costs
            .windows(2)
            .all(|pair| pair[1] > pair[0] && pair[1] < pair[0] * 3)
    );
}

#[test]
fn exact_integral_projection_never_rounds_and_charges_numeric_work() {
    let mut f = Fixture::new();
    let optional = f.optional_integer;
    for (numerator, denominator, expected) in [
        (0, 1, Some(0)),
        (-42, 1, Some(-42)),
        (20, 10, Some(2)),
        (-3, 2, None),
    ] {
        let value = f
            .runtime
            .allocate_number(BigRational::new(numerator.into(), denominator.into()))
            .unwrap();
        let result = f
            .runtime
            .collection_transaction(|r| r.codec_operation(136, &[(value, 3)], optional))
            .unwrap();
        match expected {
            Some(expected) => {
                let integer = f.runtime.variant_payload(result, optional, 0, 0).unwrap();
                assert_eq!(f.runtime.get(integer).unwrap(), &BigInt::from(expected));
            }
            None => assert_eq!(f.runtime.variant(result, optional).unwrap().case, 1),
        }
    }
    let huge: BigInt = BigInt::from(1u8) << 4096;
    let value = f
        .runtime
        .allocate_number(BigRational::from_integer(huge.clone()))
        .unwrap();
    let before = f.runtime.steps;
    let result = f
        .runtime
        .collection_transaction(|r| r.codec_operation(136, &[(value, 3)], optional))
        .unwrap();
    let integer = f.runtime.variant_payload(result, optional, 0, 0).unwrap();
    assert_eq!(f.runtime.get(integer).unwrap(), &huge);
    assert!(f.runtime.steps - before >= 64);
}

#[test]
fn json_boundaries_preserve_values_and_canonicalize_only_reconstruction() {
    let mut f = Fixture::new();
    let text = f.string("e\u{301}\0\u{ffff}");
    let number = f.number(1234567890123456789, 8);
    let nested = f.object(&[("z", text), ("a", number)]);
    let list = f.list_value(&[nested, text]);
    let root = f.object(&[("z", list), ("a", nested)]);
    let original = f
        .runtime
        .collection_transaction(|r| r.json_operation(64, &[(root, f.node)], f.json))
        .unwrap();
    let before = f
        .runtime
        .collection_transaction(|r| r.json_operation(67, &[(original, f.json)], 4))
        .unwrap();
    let tree = f
        .runtime
        .collection_transaction(|r| r.json_operation(138, &[(original, f.json)], f.tree))
        .unwrap();
    assert_eq!(f.runtime.rf(tree, f.tree, 0).unwrap(), root);
    let rebuilt = f
        .runtime
        .collection_transaction(|r| r.json_operation(139, &[(tree, f.tree)], f.json))
        .unwrap();
    let after = f
        .runtime
        .collection_transaction(|r| r.json_operation(67, &[(rebuilt, f.json)], 4))
        .unwrap();
    let canonical = f
        .runtime
        .collection_transaction(|r| r.json_operation(68, &[(original, f.json)], 4))
        .unwrap();
    assert_ne!(
        f.runtime.get_string(before).unwrap(),
        f.runtime.get_string(after).unwrap()
    );
    assert_eq!(
        f.runtime.get_string(canonical).unwrap(),
        f.runtime.get_string(after).unwrap()
    );
    assert!(f.runtime.values_equal(original, rebuilt, f.json).unwrap());
    let unchanged = f
        .runtime
        .collection_transaction(|r| r.json_operation(67, &[(original, f.json)], 4))
        .unwrap();
    assert_eq!(
        f.runtime.get_string(before).unwrap(),
        f.runtime.get_string(unchanged).unwrap()
    );
}

#[test]
fn json_format_ceiling_faults_and_rollback_remain_separate_from_tree_admission() {
    let mut f = Fixture::new();
    let mut node = f.null();
    for _ in 0..129 {
        node = f.list_value(&[node]);
    }
    let tree = f.runtime.build_record(f.tree, &[node]).unwrap();
    let before = f.runtime.live_values();
    let result = f
        .runtime
        .collection_transaction(|r| r.json_operation(139, &[(tree, f.tree)], f.json));
    assert!(result.is_err());
    assert_eq!(f.runtime.live_values(), before);
    let checked = f.check(node, [130, 129, 0, 0]).unwrap();
    f.assert_passed(checked);
    let expansion = f.string(&"\0".repeat(rava_format::MAX_OUTPUT / 6 + 1));
    let tree = f.runtime.build_record(f.tree, &[expansion]).unwrap();
    let before = f.runtime.live_values();
    assert!(
        f.runtime
            .collection_transaction(|r| r.json_operation(139, &[(tree, f.tree)], f.json))
            .is_err()
    );
    assert_eq!(f.runtime.live_values(), before);
}

#[test]
fn long_equal_prefix_keys_charge_comparison_work_before_sorting_completes() {
    let mut costs = vec![];
    for prefix in [4096, 8192, 16384] {
        let mut f = Fixture::new();
        let null = f.null();
        let keys = (0..16)
            .rev()
            .map(|i| format!("{}{i:02}", "é".repeat(prefix / 2)))
            .collect::<Vec<_>>();
        let fields = keys
            .iter()
            .map(|key| (key.as_str(), null))
            .collect::<Vec<_>>();
        let object = f.object(&fields);
        let dictionary = f
            .runtime
            .variant_payload(object, f.node, 5, f.dictionary)
            .unwrap();
        let (mut entries, pair) = f.runtime.carrier_values(dictionary, f.dictionary).unwrap();
        let before = f.runtime.steps;
        f.runtime
            .collection_transaction(|r| {
                r.codec_sort_entries(&mut entries, pair)?;
                Ok(0)
            })
            .unwrap();
        let cost = f.runtime.steps - before;
        costs.push(cost);
        let before = f.runtime.steps;
        f.runtime.limits.steps = Some(before + cost / 2);
        let fault = f.runtime.collection_transaction(|r| {
            r.codec_sort_entries(&mut entries, pair)?;
            Ok(0)
        });
        assert!(fault.is_err());
    }
    assert!(
        costs
            .windows(2)
            .all(|pair| pair[1] > pair[0] * 3 / 2 && pair[1] < pair[0] * 3)
    );
}

#[test]
fn native_codec_admission_rejects_forged_standard_and_generic_identity() {
    use rava_source::identity::{ModuleIdentity, SymbolKind};
    for mode in 0..8 {
        let mut f = Fixture::new();
        let null = f.null();
        let tree = f.runtime.build_record(f.tree, &[null]).unwrap();
        let n = f.runtime.natural(f.nat, 1).unwrap();
        let limits = f.runtime.build_record(f.limits, &[n; 4]).unwrap();
        let failure = f.runtime.payload_kind(f.result, 1).unwrap();
        let kind = if mode == 2 { failure } else { f.limits };
        let metadata = f.runtime.metadata.get_mut(&kind).unwrap();
        let nominal = metadata.nominal.as_mut().unwrap();
        match mode {
            0 => {
                nominal.declaration.module = ModuleIdentity::Project {
                    domain: "Rava.Codec".into(),
                }
            }
            1 => {
                nominal.declaration.module = ModuleIdentity::Standard {
                    bundle_digest: "0".repeat(64),
                    domain: "Rava.Codec".into(),
                }
            }
            2 => nominal.arguments.swap(0, 1),
            3 => nominal.public = false,
            4 => nominal.declaration.kind = SymbolKind::Variant,
            5 => nominal.declaration.name = vec!["Other".into()],
            6 => nominal.arguments.push(0),
            _ => metadata.nominal = None,
        }
        let before = f.runtime.live_values();
        let result = f.runtime.collection_transaction(|r| {
            r.codec_operation(137, &[(tree, f.tree), (limits, f.limits)], f.result)
        });
        assert!(
            matches!(result, Err(RuntimeError::Verification(ref error)) if error.1.check == rava_core::verification::Check::CollectionElementOrResultTypeMismatch),
            "mode {mode}: {result:?}"
        );
        assert_eq!(f.runtime.live_values(), before);
    }
}

#[test]
fn fixture_seals_all_layouts_roles_labels_and_nominal_identities() {
    let mut f = Fixture::new();
    assert!(f.runtime.schemas_sealed);
    assert!(
        f.runtime
            .metadata
            .iter()
            .all(|(&kind, _)| !f.runtime.display_type(kind, "").is_empty())
    );
    let null = f.null();
    let outcome = f.check(null, [1, 0, 0, 0]).unwrap();
    assert_eq!(f.runtime.variant(outcome, f.result).unwrap().case, 0);
}

#[test]
fn integral_numeric_work_and_retained_storage_scale_with_magnitude() {
    let mut costs = Vec::new();
    let mut storage = Vec::new();
    for bits in [4096, 8192, 16384] {
        let mut f = Fixture::new();
        let integer = BigInt::from(1u8) << bits;
        let value = f
            .runtime
            .allocate_number(BigRational::from_integer(integer))
            .unwrap();
        let before_steps = f.runtime.steps;
        let before_storage = f.runtime.charged_bytes;
        let result = f
            .runtime
            .collection_transaction(|r| r.codec_operation(136, &[(value, 3)], f.optional_integer))
            .unwrap();
        assert_eq!(
            f.runtime.variant(result, f.optional_integer).unwrap().case,
            0
        );
        costs.push(f.runtime.steps - before_steps);
        storage.push(f.runtime.charged_bytes - before_storage);
        let before_live = f.runtime.live_values();
        f.runtime.limits.steps = Some(f.runtime.steps + costs.last().unwrap() / 2);
        assert!(
            f.runtime
                .collection_transaction(|r| r.codec_operation(
                    136,
                    &[(value, 3)],
                    f.optional_integer
                ))
                .is_err()
        );
        assert_eq!(f.runtime.live_values(), before_live);
    }
    assert!(costs.windows(2).all(|v| v[1] > v[0] && v[1] < 3 * v[0]));
    assert!(storage.windows(2).all(|v| v[1] > v[0] && v[1] < 3 * v[0]));
}
