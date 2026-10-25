//! Direct dynamic-tree tests for cardinality, retained sharing and bounded failure.
use num_bigint::BigInt;
use rava_runtime::{
    Handle, Limits, NO_PAYLOAD, RECORD_KIND_BASE, Runtime, RuntimeError, VARIANT_KIND_BASE,
};
use std::collections::BTreeMap;

struct World {
    r: Runtime,
    next_record: u32,
    next_variant: u32,
    fields: BTreeMap<u32, Vec<u32>>,
    lists: BTreeMap<u32, (u32, u32)>,
    element: BTreeMap<u32, u32>,
}
impl World {
    fn new(values: usize, heap: usize) -> Self {
        Self {
            r: Runtime::with_heap_budget(
                Limits {
                    values,
                    frames: 8,
                    bits: 4096,
                    steps: None,
                },
                heap,
            ),
            next_record: RECORD_KIND_BASE,
            next_variant: VARIANT_KIND_BASE,
            fields: BTreeMap::new(),
            lists: BTreeMap::new(),
            element: BTreeMap::new(),
        }
    }
    fn role(&mut self, kind: u32, role: u32, label: &str) {
        self.r.type_role(kind, role).unwrap();
        for ch in label.chars() {
            self.r.type_label(kind, ch as u32).unwrap();
        }
    }
    fn record(&mut self, role: u32, label: &str, fields: &[(&str, u32)]) -> u32 {
        let kind = self.next_record;
        self.next_record += 1;
        self.r.schema_begin(kind, fields.len()).unwrap();
        for ch in format!("{label}{kind}").chars() {
            self.r.schema_name(kind, None, ch as u32).unwrap();
        }
        for (i, (name, ty)) in fields.iter().enumerate() {
            self.r.schema_field(kind, i, *ty).unwrap();
            for ch in name.chars() {
                self.r.schema_name(kind, Some(i), ch as u32).unwrap();
            }
        }
        self.fields
            .insert(kind, fields.iter().map(|(_, ty)| *ty).collect());
        self.role(kind, role, label);
        kind
    }
    fn variant(&mut self, role: u32, label: &str, cases: &[(&str, u32)]) -> u32 {
        let kind = self.next_variant;
        self.next_variant += 1;
        self.variant_at(kind, role, label, cases);
        kind
    }
    fn variant_at(&mut self, kind: u32, role: u32, label: &str, cases: &[(&str, u32)]) {
        self.r.variant_schema_begin(kind, cases.len()).unwrap();
        self.finish_variant(kind, role, label, cases);
    }
    fn finish_variant(&mut self, kind: u32, role: u32, label: &str, cases: &[(&str, u32)]) {
        for ch in format!("{label}{kind}").chars() {
            self.r.variant_schema_name(kind, None, ch as u32).unwrap();
        }
        for (i, (name, ty)) in cases.iter().enumerate() {
            self.r.variant_schema_case(kind, i, *ty).unwrap();
            for ch in name.chars() {
                self.r
                    .variant_schema_name(kind, Some(i), ch as u32)
                    .unwrap();
            }
        }
        self.role(kind, role, label);
    }
    fn list(&mut self, element: u32) -> u32 {
        if let Some((kind, _)) = self.lists.get(&element) {
            return *kind;
        }
        let kind = self.next_variant;
        self.next_variant += 1;
        let pair = self.record(3, "Pair", &[("left", element), ("right", kind)]);
        self.variant_at(kind, 4, "List", &[("Empty", NO_PAYLOAD), ("Cons", pair)]);
        self.lists.insert(element, (kind, pair));
        self.element.insert(kind, element);
        kind
    }
    fn dictionary(&mut self, key: u32, value: u32) -> (u32, u32, u32) {
        let pair = self.record(3, "Entry", &[("left", key), ("right", value)]);
        let list = self.list(pair);
        let dict = self.record(10, "Dictionary", &[("entries", list)]);
        (dict, list, pair)
    }
    fn value(&mut self, kind: u32, fields: &[u64]) -> Handle {
        let handle = self.r.start_record(kind).unwrap();
        for (i, value) in fields.iter().enumerate() {
            self.r
                .record_set(handle, i, *value, self.fields[&kind][i])
                .unwrap();
        }
        self.r.seal_record(handle).unwrap()
    }
    fn list_value(&mut self, kind: u32, values: &[u64]) -> Handle {
        let element = self.element[&kind];
        let pair = self.lists[&element].1;
        let mut tail = self.r.new_variant(kind, 0, 0, NO_PAYLOAD).unwrap();
        for value in values.iter().rev() {
            let link = self.value(pair, &[*value, tail]);
            tail = self.r.new_variant(kind, 1, link, pair).unwrap();
        }
        tail
    }
    fn read(&mut self, mut list: u64, kind: u32) -> Vec<u64> {
        let element = self.element[&kind];
        let link_kind = self.lists[&element].1;
        let mut values = vec![];
        while !self.r.is_variant_case(list, kind, 0).unwrap() {
            let link = self.r.variant_payload(list, kind, 1, link_kind).unwrap();
            values.push(self.r.project_record(link, link_kind, 0, element).unwrap());
            list = self.r.project_record(link, link_kind, 1, kind).unwrap();
            assert!(values.len() < 100_000);
        }
        values
    }
}
struct TreeWorld {
    w: World,
    node: u32,
    tree: u32,
    nodes: u32,
    object: u32,
    entries: u32,
    entry: u32,
    finite: u32,
    finite_result: u32,
    json_issue: u32,
    json: u32,
    json_result: u32,
    selector: u32,
    selector_result: u32,
    selector_issue: u32,
    selector_error: u32,
    optional: u32,
    selection_result: u32,
    replacement_result: u32,
    selection_issue: u32,
    ambiguity: u32,
}
impl TreeWorld {
    fn new(values: usize, heap: usize) -> Self {
        let mut w = World::new(values, heap);
        let node = w.next_variant;
        w.next_variant += 1;
        w.r.variant_schema_begin(node, 6).unwrap();
        let nodes = w.list(node);
        let (object, entries, entry) = w.dictionary(4, node);
        let finite = w.record(20, "FiniteDecimal", &[("value", 3)]);
        w.finish_variant(
            node,
            18,
            "DataNode",
            &[
                ("NullNode", NO_PAYLOAD),
                ("BoolNode", 1),
                ("NumberNode", finite),
                ("StringNode", 4),
                ("ListNode", nodes),
                ("ObjectNode", object),
            ],
        );
        let tree = w.record(19, "DataTree", &[("root", node)]);
        let nat = w.record(6, "Nat", &[("value", 0)]);
        let indexed = w.record(3, "IndexedField", &[("left", 4), ("right", nat)]);
        let step = w.variant(
            22,
            "SelectorStep",
            &[("Wildcard", NO_PAYLOAD), ("Field", 4), ("Indexed", indexed)],
        );
        let steps = w.list(step);
        let selector = w.record(21, "Selector", &[("steps", steps)]);
        let inline = w.next_variant;
        w.next_variant += 1;
        w.r.variant_schema_begin(inline, 3).unwrap();
        let block = w.next_variant;
        w.next_variant += 1;
        w.r.variant_schema_begin(block, 3).unwrap();
        let inlines = w.list(inline);
        let content = w.list(block);
        let annotation = w.record(34, "TextAnnotation", &[("name", 4), ("value", 4)]);
        let annotations = w.list(annotation);
        let reference = w.variant(1, "Option", &[("Present", 4), ("Absent", NO_PAYLOAD)]);
        let provenance = w.record(
            34,
            "TextProvenance",
            &[("source", 4), ("operation", 4), ("reference", reference)],
        );
        let provenance = w.list(provenance);
        let span = w.record(
            34,
            "TextSpan",
            &[("children", inlines), ("annotations", annotations)],
        );
        let text = w.record(
            16,
            "Text",
            &[
                ("content", content),
                ("language", 4),
                ("annotations", annotations),
                ("provenance", provenance),
            ],
        );
        w.finish_variant(
            inline,
            35,
            "TextInline",
            &[("Literal", 4), ("Span", span), ("LineBreak", NO_PAYLOAD)],
        );
        let pieces = w.list(text);
        w.finish_variant(
            block,
            35,
            "TextBlock",
            &[
                ("Paragraph", inlines),
                ("Section", text),
                ("Joined", pieces),
            ],
        );
        let selector_error = w.record(
            23,
            "SelectorError",
            &[("offset", nat), ("explanation", text)],
        );
        let selector_issue = w.variant(29, "SelectorIssue", &[("Invalid", selector_error)]);
        let selector_result = w.variant(
            2,
            "SelectorOutcome",
            &[("Perfect", selector), ("Imperfect", selector_issue)],
        );
        let strings = w.list(4);
        let ambiguity = w.record(24, "Ambiguity", &[("count", nat), ("locations", strings)]);
        let selection_issue = w.variant(
            30,
            "SelectionIssue",
            &[("Missing", NO_PAYLOAD), ("Ambiguous", ambiguity)],
        );
        let optional = w.variant(1, "MaybeNode", &[("Present", node), ("Absent", NO_PAYLOAD)]);
        let selection_result = w.variant(
            2,
            "SelectionOutcome",
            &[("Perfect", optional), ("Imperfect", selection_issue)],
        );
        let replacement_result = w.variant(
            2,
            "ReplacementOutcome",
            &[("Perfect", tree), ("Imperfect", selection_issue)],
        );
        let json_issue = w.variant(
            32,
            "JsonIssue",
            &[
                ("NonTerminatingNumber", NO_PAYLOAD),
                ("MalformedSyntax", NO_PAYLOAD),
                ("DuplicateKey", NO_PAYLOAD),
                ("UnsupportedValue", NO_PAYLOAD),
            ],
        );
        let finite_result = w.variant(
            2,
            "FiniteOutcome",
            &[("Perfect", finite), ("Imperfect", json_issue)],
        );
        let json = w.record(36, "Json", &[("root", node)]);
        let json_result = w.variant(
            2,
            "JsonOutcome",
            &[("Perfect", json), ("Imperfect", json_issue)],
        );
        w.r.enter().unwrap();
        Self {
            w,
            node,
            tree,
            nodes,
            object,
            entries,
            entry,
            finite,
            finite_result,
            json_issue,
            json,
            json_result,
            selector,
            selector_result,
            selector_issue,
            selector_error,
            optional,
            selection_result,
            replacement_result,
            selection_issue,
            ambiguity,
        }
    }
    fn default() -> Self {
        Self::new(100_000, 64 * 1024 * 1024)
    }
    fn text(&mut self, value: &str) -> u64 {
        let value = self.w.r.allocate_string(value.into()).unwrap();
        self.w.r.new_variant(self.node, 3, value, 4).unwrap()
    }
    fn list(&mut self, values: &[u64]) -> u64 {
        let list = self.w.list_value(self.nodes, values);
        self.w
            .r
            .new_variant(self.node, 4, list, self.nodes)
            .unwrap()
    }
    fn object(&mut self, entries: &[(&str, u64)]) -> u64 {
        let mut values = Vec::new();
        for (key, value) in entries {
            let key = self.w.r.allocate_string((*key).into()).unwrap();
            values.push(self.w.value(self.entry, &[key, *value]));
        }
        let pairs = self.w.list_value(self.entries, &values);
        let dictionary = self
            .w
            .r
            .collection(2, &[(pairs, self.entries)], self.object)
            .unwrap();
        self.w
            .r
            .new_variant(self.node, 5, dictionary, self.object)
            .unwrap()
    }
    fn root(&mut self, node: u64) -> u64 {
        self.w.value(self.tree, &[node])
    }
    fn compile(&mut self, text: &str) -> Result<u64, RuntimeError> {
        let text = self.w.r.allocate_string(text.into())?;
        self.w.r.collection(19, &[(text, 4)], self.selector_result)
    }
    fn selector(&mut self, text: &str) -> u64 {
        let result = self.compile(text).unwrap();
        self.w
            .r
            .variant_payload(result, self.selector_result, 0, self.selector)
            .unwrap()
    }
    fn field(&mut self, value: u64, kind: u32, index: usize) -> u64 {
        self.w
            .r
            .project_record(value, kind, index, self.w.fields[&kind][index])
            .unwrap()
    }
    fn string(&mut self, value: u64) -> String {
        let text = self.w.r.variant_payload(value, self.node, 3, 4).unwrap();
        self.w.r.get_string(text).unwrap().to_owned()
    }
    fn selected(&mut self, input: u64, selector: u64) -> Vec<u64> {
        let values = self
            .w
            .r
            .collection(
                20,
                &[(input, self.tree), (selector, self.selector)],
                self.nodes,
            )
            .unwrap();
        self.w.read(values, self.nodes)
    }
    fn selected_strings(&mut self, input: u64, selector: u64) -> Vec<String> {
        self.selected(input, selector)
            .into_iter()
            .map(|v| self.string(v))
            .collect()
    }
    fn selection(&mut self, input: u64, selector: u64) -> u64 {
        self.w
            .r
            .collection(
                21,
                &[(input, self.tree), (selector, self.selector)],
                self.selection_result,
            )
            .unwrap()
    }
    fn ambiguity_details(&mut self, outcome: u64, outcome_kind: u32) -> (BigInt, Vec<String>) {
        let issue = self
            .w
            .r
            .variant_payload(outcome, outcome_kind, 1, self.selection_issue)
            .unwrap();
        let details = self
            .w
            .r
            .variant_payload(issue, self.selection_issue, 1, self.ambiguity)
            .unwrap();
        let count = self.field(details, self.ambiguity, 0);
        let nat = self.w.fields[&self.ambiguity][0];
        let integer = self.field(count, nat, 0);
        let count = self.w.r.get(integer).unwrap().clone();
        let locations = self.field(details, self.ambiguity, 1);
        let strings = self.w.fields[&self.ambiguity][1];
        let locations = self
            .w
            .read(locations, strings)
            .into_iter()
            .map(|s| self.w.r.get_string(s).unwrap().to_owned())
            .collect();
        (count, locations)
    }
}
#[test]
fn selector_errors_preserve_original_offsets_and_step_limits() {
    let mut t = TreeWorld::default();
    for (source, offset) in [
        ("", 0),
        ("1users", 0),
        ("users[-1]", 6),
        ("users[]", 6),
        ("users[1", 7),
        ("users > ", 8),
        ("users.name", 5),
        ("*[0]", 1),
        ("users > á", 8),
    ] {
        let outcome = t.compile(source).unwrap();
        let reason =
            t.w.r
                .variant_payload(outcome, t.selector_result, 1, t.selector_issue)
                .unwrap();
        let detail =
            t.w.r
                .variant_payload(reason, t.selector_issue, 0, t.selector_error)
                .unwrap();
        let nat = t.field(detail, t.selector_error, 0);
        let nat_kind = t.w.fields[&t.selector_error][0];
        let raw = t.field(nat, nat_kind, 0);
        assert_eq!(t.w.r.get(raw).unwrap(), &BigInt::from(offset), "{source}");
    }
    let valid = std::iter::repeat_n("*", 512)
        .collect::<Vec<_>>()
        .join(" > ");
    let result = t.compile(&valid).unwrap();
    assert!(t.w.r.is_variant_case(result, t.selector_result, 0).unwrap());
    let invalid = valid + " > *";
    let result = t.compile(&invalid).unwrap();
    assert!(t.w.r.is_variant_case(result, t.selector_result, 1).unwrap());
    let invalid_index = "users[".to_owned() + &"9".repeat(4097) + "]";
    let result = t.compile(&invalid_index).unwrap();
    assert!(t.w.r.is_variant_case(result, t.selector_result, 1).unwrap());
}
#[test]
fn wildcard_objects_sort_keys_and_lists_keep_source_order() {
    let mut t = TreeWorld::default();
    let a = t.text("first");
    let b = t.text("second");
    let object = t.object(&[("z", b), ("a", a)]);
    let input = t.root(object);
    let selector = t.selector("*");
    assert_eq!(t.selected_strings(input, selector), ["first", "second"]);
    let list = t.list(&[b, a]);
    let input = t.root(list);
    assert_eq!(t.selected_strings(input, selector), ["second", "first"]);
}
#[test]
fn repeated_shared_nodes_keep_distinct_locations_and_safe_diagnostics() {
    let mut t = TreeWorld::default();
    let shared = t.text("PRIVATE_VALUE");
    let root = t.object(&[("PRIVATE_KEY_Z", shared), ("PRIVATE_KEY_A", shared)]);
    let input = t.root(root);
    let selector = t.selector("*");
    let outcome = t.selection(input, selector);
    let (count, locations) = t.ambiguity_details(outcome, t.selection_result);
    assert_eq!(count, 2.into());
    assert_eq!(locations, ["/0", "/1"]);
    let replacement = t.text("changed");
    let replaced =
        t.w.r
            .collection(
                22,
                &[
                    (input, t.tree),
                    (selector, t.selector),
                    (replacement, t.node),
                ],
                t.replacement_result,
            )
            .unwrap();
    assert_eq!(
        t.ambiguity_details(replaced, t.replacement_result).0,
        2.into()
    );
    assert_eq!(
        t.selected_strings(input, selector),
        ["PRIVATE_VALUE", "PRIVATE_VALUE"]
    );
}
#[test]
fn immutable_replacement_updates_one_path_and_retains_shared_siblings() {
    let mut t = TreeWorld::default();
    let leaf = t.text("original");
    let shared = t.object(&[("target", leaf)]);
    let root = t.object(&[("left", shared), ("right", shared)]);
    let input = t.root(root);
    let selector = t.selector("left > target");
    let replacement = t.text("changed");
    let result =
        t.w.r
            .collection(
                22,
                &[
                    (input, t.tree),
                    (selector, t.selector),
                    (replacement, t.node),
                ],
                t.replacement_result,
            )
            .unwrap();
    let changed =
        t.w.r
            .variant_payload(result, t.replacement_result, 0, t.tree)
            .unwrap();
    assert_eq!(t.selected_strings(input, selector), ["original"]);
    assert_eq!(t.selected_strings(changed, selector), ["changed"]);
    let right = t.selector("right > target");
    assert_eq!(t.selected_strings(changed, right), ["original"]);
    let root = t.field(changed, t.tree, 0);
    let dictionary = t.w.r.variant_payload(root, t.node, 5, t.object).unwrap();
    let entries = t.field(dictionary, t.object, 0);
    let values = t.w.read(entries, t.entries);
    let retained = t.field(values[1], t.entry, 1);
    assert_eq!(retained, shared);
}
#[test]
fn absent_incompatible_and_huge_index_selections_have_empty_cardinality() {
    let mut t = TreeWorld::default();
    let leaf = t.text("present");
    let list = t.list(&[leaf]);
    let root = t.object(&[("items", list)]);
    let input = t.root(root);
    for source in [
        "missing".to_string(),
        "Items[0]".to_string(),
        "items[1]".to_string(),
        "items[0] > child".to_string(),
        format!("items[{}]", "9".repeat(80)),
    ] {
        let selector = t.selector(&source);
        assert!(t.selected(input, selector).is_empty(), "{source}");
        let outcome = t.selection(input, selector);
        let optional =
            t.w.r
                .variant_payload(outcome, t.selection_result, 0, t.optional)
                .unwrap();
        assert!(t.w.r.is_variant_case(optional, t.optional, 1).unwrap());
        let replaced =
            t.w.r
                .collection(
                    22,
                    &[(input, t.tree), (selector, t.selector), (leaf, t.node)],
                    t.replacement_result,
                )
                .unwrap();
        let reason =
            t.w.r
                .variant_payload(replaced, t.replacement_result, 1, t.selection_issue)
                .unwrap();
        assert!(t.w.r.is_variant_case(reason, t.selection_issue, 0).unwrap());
    }
}
#[test]
fn deep_tree_selection_and_replacement_use_bounded_control_stack() {
    let mut t = TreeWorld::default();
    let leaf = t.text("deep");
    let mut root = leaf;
    for _ in 0..300 {
        root = t.list(&[root]);
    }
    let input = t.root(root);
    let path = std::iter::repeat_n("*", 300)
        .collect::<Vec<_>>()
        .join(" > ");
    let selector = t.selector(&path);
    assert_eq!(t.selected_strings(input, selector), ["deep"]);
    let replacement = t.text("changed");
    let result =
        t.w.r
            .collection(
                22,
                &[
                    (input, t.tree),
                    (selector, t.selector),
                    (replacement, t.node),
                ],
                t.replacement_result,
            )
            .unwrap();
    let changed =
        t.w.r
            .variant_payload(result, t.replacement_result, 0, t.tree)
            .unwrap();
    assert_eq!(t.selected_strings(changed, selector), ["changed"]);
    assert_eq!(t.selected_strings(input, selector), ["deep"]);
    assert_eq!(t.w.r.frame_count(), 1);
}
#[test]
fn finite_decimals_retain_exact_values_and_reject_other_denominators() {
    use num_rational::BigRational;
    let mut t = TreeWorld::default();
    for denominator in 1..=90 {
        let number = BigRational::new(1.into(), denominator.into());
        let value = t.w.r.allocate_number(number.clone()).unwrap();
        let result =
            t.w.r
                .collection(18, &[(value, 3)], t.finite_result)
                .unwrap();
        let mut reduced = denominator;
        while reduced % 2 == 0 {
            reduced /= 2;
        }
        while reduced % 5 == 0 {
            reduced /= 5;
        }
        assert_eq!(
            t.w.r.is_variant_case(result, t.finite_result, 0).unwrap(),
            reduced == 1
        );
        if reduced == 1 {
            let finite =
                t.w.r
                    .variant_payload(result, t.finite_result, 0, t.finite)
                    .unwrap();
            let raw = t.field(finite, t.finite, 0);
            assert_eq!(t.w.r.get_number(raw).unwrap(), &number);
        } else {
            let issue =
                t.w.r
                    .variant_payload(result, t.finite_result, 1, t.json_issue)
                    .unwrap();
            assert!(t.w.r.is_variant_case(issue, t.json_issue, 0).unwrap());
        }
    }
}
#[test]
fn selection_and_replacement_allocation_failures_restore_live_storage() {
    let mut t = TreeWorld::new(120, 1024 * 1024);
    let leaf = t.text("retained");
    let list = t.list(&[leaf; 12]);
    let root = t.object(&[("items", list)]);
    let input = t.root(root);
    let selector = t.selector("items > *");
    let single = t.selector("items[0]");
    // Fill the remaining budget with unrelated immutable values to force failure during output construction.
    while t.w.r.live_values() < 115 {
        t.w.r.allocate(BigInt::from(0)).unwrap();
    }
    let baseline = (t.w.r.live_values(), t.w.r.charged_bytes());
    for _ in 0..8 {
        for (operation, arguments, output) in [
            (20, vec![(input, t.tree), (selector, t.selector)], t.nodes),
            (
                21,
                vec![(input, t.tree), (selector, t.selector)],
                t.selection_result,
            ),
            (
                22,
                vec![(input, t.tree), (single, t.selector), (leaf, t.node)],
                t.replacement_result,
            ),
        ] {
            let result = t.w.r.collection(operation, &arguments, output);
            assert!(
                matches!(result, Err(RuntimeError::Limit(_))),
                "{operation}: {result:?}"
            );
            assert_eq!((t.w.r.live_values(), t.w.r.charged_bytes()), baseline);
        }
    }
    assert_eq!(t.string(leaf), "retained");
}
#[test]
fn repeated_selector_and_tree_operations_reclaim_iteration_allocations() {
    let mut t = TreeWorld::new(256, 256 * 1024);
    let leaf = t.text("retained");
    let root = t.object(&[("value", leaf)]);
    let input = t.root(root);
    t.w.r.renew(input, t.tree).unwrap();
    let baseline = (t.w.r.live_values(), t.w.r.charged_bytes());
    for _ in 0..500 {
        t.w.r.enter().unwrap();
        let selector = t.selector("value");
        assert_eq!(t.selected_strings(input, selector), ["retained"]);
        let result = t.selection(input, selector);
        assert!(
            t.w.r
                .is_variant_case(result, t.selection_result, 0)
                .unwrap()
        );
        t.w.r.leave(0, 2).unwrap();
        assert_eq!((t.w.r.live_values(), t.w.r.charged_bytes()), baseline);
    }
}

impl TreeWorld {
    fn json_parse(&mut self, text: &str) -> Result<u64, RuntimeError> {
        let source = self.w.r.allocate_string(text.into())?;
        let result = self.w.r.collection(66, &[(source, 4)], self.json_result)?;
        self.w
            .r
            .variant_payload(result, self.json_result, 0, self.json)
    }
    fn json_render(&mut self, value: u64, canonical: bool) -> Result<String, RuntimeError> {
        let text =
            self.w
                .r
                .collection(if canonical { 68 } else { 67 }, &[(value, self.json)], 4)?;
        Ok(self.w.r.get_string(text)?.into())
    }
}
#[test]
fn json_tiny_heap_parse_render_and_private_storage() {
    let mut t = TreeWorld::new(1024, 32 * 1024);
    let j = t.json_parse("{\"x\":null}").unwrap();
    assert_eq!(t.json_render(j, false).unwrap(), "{\"x\":null}");
    assert_eq!(t.w.r.start_record(t.json), Err(RuntimeError::InvalidKind));
    assert_eq!(
        t.w.r.project_record(j, t.json, 0, t.node),
        Err(RuntimeError::InvalidKind)
    );
    let node = t.w.r.collection(65, &[(j, t.json)], t.node).unwrap();
    let other = t.w.r.collection(64, &[(node, t.node)], t.json).unwrap();
    assert!(t.w.r.record_equal(j, other).unwrap());
    assert!(t.w.r.collection(65, &[(j, t.json)], 4).is_err());
    assert!(t.w.r.collection(67, &[(j, t.json)], t.json).is_err());
}
#[test]
fn json_failures_rollback_partial_values_and_keep_inputs() {
    let mut t = TreeWorld::new(64, 128 * 1024);
    let j = t.json_parse("null").unwrap();
    let input =
        t.w.r
            .allocate_string(format!("[{}0]", "0,".repeat(50)))
            .unwrap();
    let before = t.w.r.live_values();
    let bytes = t.w.r.charged_bytes();
    assert!(matches!(
        t.w.r.collection(66, &[(input, 4)], t.json_result),
        Err(RuntimeError::Limit(_))
    ));
    assert_eq!(t.w.r.live_values(), before);
    assert_eq!(t.w.r.charged_bytes(), bytes);
    assert_eq!(t.json_render(j, false).unwrap(), "null");
    let input = t.w.r.allocate_string("1e4096".into()).unwrap();
    // The World's numeric bit budget is 4096; import must release any partial values.
    let before = t.w.r.live_values();
    assert!(matches!(
        t.w.r.collection(66, &[(input, 4)], t.json_result),
        Err(RuntimeError::Limit(_))
    ));
    assert_eq!(t.w.r.live_values(), before);
}
#[test]
fn json_scope_return_and_renew_preserve_shared_descendants() {
    let mut t = TreeWorld::default();
    let original = t.json_parse("{\"z\":[1,2],\"a\":true}").unwrap();
    let baseline = t.w.r.live_values();
    for _ in 0..100 {
        t.w.r.enter().unwrap();
        let node = t.w.r.collection(65, &[(original, t.json)], t.node).unwrap();
        let copy = t.w.r.collection(64, &[(node, t.node)], t.json).unwrap();
        let copy = t.w.r.renew(copy, t.json).unwrap();
        assert!(t.w.r.record_equal(copy, original).unwrap());
        assert_eq!(
            t.json_render(copy, true).unwrap(),
            "{\"a\":true,\"z\":[1,2]}"
        );
        t.w.r.leave(0, 2).unwrap();
        assert_eq!(t.w.r.live_values(), baseline);
    }
    t.w.r.enter().unwrap();
    let retained = t.json_parse("[3]").unwrap();
    let retained = t.w.r.leave(retained, t.json).unwrap();
    assert_eq!(t.json_render(retained, false).unwrap(), "[3]");
}
#[test]
fn json_combined_subtrees_enforce_logical_expansion_and_depth() {
    let mut t = TreeWorld::new(200_000, 64 * 1024 * 1024);
    let j = t
        .json_parse(&format!("\"{}\"", "x".repeat(600_000)))
        .unwrap();
    let root = t.w.r.collection(65, &[(j, t.json)], t.node).unwrap();
    let expanded = t.list(&[root, root]);
    let baseline = t.w.r.live_values();
    assert!(matches!(
        t.w.r.collection(64, &[(expanded, t.node)], t.json),
        Err(RuntimeError::Limit(_))
    ));
    assert_eq!(t.w.r.live_values(), baseline);
    let nested = t
        .json_parse(&format!("{}null{}", "[".repeat(128), "]".repeat(128)))
        .unwrap();
    let root = t.w.r.collection(65, &[(nested, t.json)], t.node).unwrap();
    let excessive = t.list(&[root]);
    assert!(matches!(
        t.w.r.collection(64, &[(excessive, t.node)], t.json),
        Err(RuntimeError::Limit(_))
    ));
}
#[test]
fn json_metadata_rejects_fake_root_and_payload_bearing_issue() {
    let mut w = World::new(100, 100_000);
    w.record(36, "Json", &[("root", 4)]);
    assert!(w.r.enter().is_err());
    let mut w = World::new(100, 100_000);
    w.variant(
        32,
        "JsonIssue",
        &[
            ("NonTerminatingNumber", NO_PAYLOAD),
            ("MalformedSyntax", 4),
            ("DuplicateKey", NO_PAYLOAD),
            ("UnsupportedValue", NO_PAYLOAD),
        ],
    );
    assert!(w.r.enter().is_err());
}
