use super::super::{
    graph::{LocalIdentityContext, edge_offsets, identify_local},
    identity::{Record, Writer, canonical, hash, measured_len, serialized_len, storage},
    inputs::{LocalDiscovery, LocalMetadataBudget, LocalNode, LocalNodeInput},
};
use crate::package::external::{Digest, MAX_METADATA_BYTES};
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};
use std::{collections::BTreeMap, path::Path};

fn source(name: &str, text: &str) -> SourceSnapshot {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
        .as_ref()
        .clone()
}
fn context(digit: char) -> LocalIdentityContext {
    LocalIdentityContext::new(
        "0.1/M06-04-tasks",
        Digest::parse(&digit.to_string().repeat(64)).unwrap(),
    )
    .unwrap()
}
fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/package-metadata")
            .join(name),
    )
    .unwrap()
}
fn fixture_source(name: &str) -> SourceSnapshot {
    source(name, std::str::from_utf8(&fixture(name)).unwrap())
}
fn golden(parent: &str) -> LocalDiscovery {
    LocalDiscovery::from_snapshots(vec![
        LocalNodeInput {
            manifest: fixture_source(&format!("{parent}-rava.toml")),
            files: vec![(
                "application.rava".into(),
                fixture_source(&format!("{parent}-source.rava")),
            )],
            local_edges: BTreeMap::from([("Library".into(), 1)]),
        },
        LocalNodeInput {
            manifest: fixture_source("leaf-rava.toml"),
            files: vec![("src/café.rava".into(), fixture_source("leaf-source.rava"))],
            local_edges: BTreeMap::new(),
        },
    ])
    .unwrap()
}

#[test]
fn complete_golden_envelopes_match_original_bytes_and_local_instances() {
    for parent in ["parent", "parent-relocated"] {
        let discovery = golden(parent);
        let graph = identify_local(&discovery, &context('1')).unwrap();
        for (index, name) in [(0, parent), (1, "leaf")] {
            let node = &graph.nodes()[index];
            assert_eq!(
                node.manifest_bytes(),
                fixture(&format!("{name}-manifest.json"))
            );
            assert_eq!(
                node.content_bytes(),
                fixture(&format!("{name}-content.json"))
            );
            assert_eq!(
                node.instance_digest(),
                &hash(&fixture(&format!("{name}-instance.json")))
            );
            assert_eq!(
                discovery.nodes()[index].input_digest(),
                &hash(&fixture(&format!("{name}-input.json")))
            );
        }
        assert_eq!(graph.instances().len(), 2);
        assert_eq!(graph.modules().len(), 2);
        assert_eq!(graph.semantic_context().standard_bundle_digest, None);
    }
    let original = golden("parent");
    let relocated = golden("parent-relocated");
    assert_ne!(
        original.nodes()[0].input_digest(),
        relocated.nodes()[0].input_digest()
    );
    assert_eq!(
        identify_local(&original, &context('1')).unwrap().root(),
        identify_local(&relocated, &context('2')).unwrap().root()
    );
}

const PROJECT: &str = "[project]\nname='local identity'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
fn node(index: usize, children: &[(String, u32)], files: usize, version: usize) -> LocalNodeInput {
    let mut text = PROJECT.to_owned();
    if index != 0 {
        text.push_str(&format!(
            "[package]\nname='library'\nversion='1.0.{version}'\nexports=[]\n"
        ));
    }
    text.push_str("[modules]\n");
    let mut sources = Vec::new();
    for item in 0..files {
        let domain = format!("Value{item:03}");
        let path = format!("value{item:03}.rava");
        text.push_str(&format!("{domain}='{path}'\n"));
        sources.push((
            path.clone(),
            source(
                &format!("/{index}/{path}"),
                &format!("domain {domain}\npublic def answer() ret Int =\n  return 42\n"),
            ),
        ));
    }
    for (alias, _) in children {
        text.push_str(&format!("[dependencies.{alias}]\npath='../{alias}'\n"));
    }
    LocalNodeInput {
        manifest: source(&format!("/{index}/rava.toml"), &text),
        files: sources,
        local_edges: children.iter().cloned().collect(),
    }
}

#[test]
fn adjacency_indexes_each_edge_once_and_admits_offsets_before_traversal() {
    use std::cell::Cell;
    for branches in [1, 8] {
        let mut inputs = vec![node(
            0,
            &(1..=branches)
                .map(|index| (format!("Branch{index:02}"), index as u32))
                .collect::<Vec<_>>(),
            0,
            0,
        )];
        for index in 1..=branches {
            inputs.push(node(
                index,
                &(0..64)
                    .map(|leaf| (format!("Leaf{leaf:02}"), (branches + 1 + leaf) as u32))
                    .collect::<Vec<_>>(),
                0,
                0,
            ));
        }
        for index in branches + 1..branches + 65 {
            inputs.push(node(index, &[], 0, 0));
        }
        let discovery = LocalDiscovery::from_snapshots(inputs).unwrap();
        let count = discovery.nodes().len();
        let anchor = discovery.nodes()[0].manifest_source().span(0..0).ok();
        let charge = storage::<usize>(count + 1);
        let mut budget =
            LocalMetadataBudget::from_retained(MAX_METADATA_BYTES - charge, anchor).unwrap();
        let visits = Cell::new(0);
        let offsets = edge_offsets(
            count,
            discovery
                .edges()
                .iter()
                .inspect(|_| visits.set(visits.get() + 1)),
            &mut budget,
            anchor,
        )
        .unwrap();
        assert_eq!(visits.get(), branches * 65);
        assert_eq!(visits.get(), discovery.edges().len());
        assert_eq!(budget.used(), MAX_METADATA_BYTES);
        assert_eq!(offsets.len(), count + 1);
        assert_eq!(offsets[0], 0);
        assert_eq!(offsets[count], discovery.edges().len());
        for index in 0..count {
            let children = &discovery.edges()[offsets[index]..offsets[index + 1]];
            assert!(
                children
                    .iter()
                    .all(|edge| edge.from().number() as usize == index)
            );
            assert!(
                children
                    .windows(2)
                    .all(|pair| pair[0].alias() < pair[1].alias())
            );
            assert_eq!(
                children.len(),
                if index == 0 {
                    branches
                } else if index <= branches {
                    64
                } else {
                    0
                }
            );
        }
        drop(offsets);
        budget.release(charge);
        assert_eq!(budget.used(), MAX_METADATA_BYTES - charge);

        let mut short =
            LocalMetadataBudget::from_retained(MAX_METADATA_BYTES - charge + 1, anchor).unwrap();
        visits.set(0);
        let error = edge_offsets(
            count,
            discovery
                .edges()
                .iter()
                .inspect(|_| visits.set(visits.get() + 1)),
            &mut short,
            anchor,
        )
        .unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
        assert_eq!(visits.get(), 0);
        assert_eq!(error.labels[0].span, anchor.unwrap());
    }
}

#[test]
fn shared_descendant_depth_includes_the_completed_suffix() {
    fn inputs(prefix: usize, shortened: bool) -> (Vec<LocalNodeInput>, usize) {
        // The A branch visits the 32-node suffix first. The Z branch then
        // reaches that same suffix through a longer prefix.
        let mut edges = vec![Vec::new(); 33 + prefix];
        edges[0] = vec![1, 33];
        for (index, children) in edges.iter_mut().enumerate().take(32).skip(1) {
            children.push(index + 1);
        }
        for (index, children) in edges.iter_mut().enumerate().skip(33) {
            children.push(if index + 1 == 33 + prefix {
                if shortened { 2 } else { 1 }
            } else {
                index + 1
            });
        }
        let mut numbers = vec![usize::MAX; edges.len()];
        numbers[0] = 0;
        let mut order = vec![0];
        let mut next = 0;
        while next < order.len() {
            for &child in &edges[order[next]] {
                if numbers[child] == usize::MAX {
                    numbers[child] = order.len();
                    order.push(child);
                }
            }
            next += 1;
        }
        let result = order
            .iter()
            .enumerate()
            .map(|(index, original)| {
                let children = edges[*original]
                    .iter()
                    .enumerate()
                    .map(|(edge, child)| {
                        let alias = if index == 0 {
                            if edge == 0 { "A" } else { "Z" }
                        } else {
                            "Next"
                        };
                        (alias.into(), numbers[*child] as u32)
                    })
                    .collect::<Vec<_>>();
                node(index, &children, 0, 0)
            })
            .collect();
        (result, numbers[32 + prefix])
    }
    let exact = LocalDiscovery::from_snapshots(inputs(31, false).0).unwrap();
    assert_eq!(exact.nodes().len(), 64);
    assert!(identify_local(&exact, &context('1')).is_ok());

    // Capture independently enforces the same longest-path contract.
    let too_deep = LocalDiscovery::from_snapshots(inputs(32, false).0).unwrap_err();
    assert!(
        too_deep
            .diagnostics
            .iter()
            .any(|error| error.code == "E_LIMIT")
    );

    // Exercise identity admission independently by changing the admitted
    // 64-level graph's final join from suffix node 2 to suffix node 1.
    let (input, join) = inputs(32, true);
    let mut discovery = LocalDiscovery::from_snapshots(input).unwrap();
    assert!(identify_local(&discovery, &context('1')).is_ok());
    let edge = discovery
        .edges
        .iter_mut()
        .find(|edge| edge.from().number() as usize == join)
        .unwrap();
    let original = edge.origin().span();
    edge.to = LocalNode(1);
    let error = identify_local(&discovery, &context('1'))
        .unwrap_err()
        .remove(0);
    assert_eq!(error.code, "E_LIMIT");
    assert_eq!(error.labels[0].span, original);
    assert!(error.message.contains("65"));
}

#[test]
fn equal_physical_copies_share_identity_and_split_after_original_source_edit() {
    let inputs = || {
        vec![
            node(0, &[("First".into(), 1), ("Second".into(), 2)], 0, 0),
            node(1, &[], 1, 0),
            node(2, &[], 1, 0),
        ]
    };
    let original = LocalDiscovery::from_snapshots(inputs()).unwrap();
    let graph = identify_local(&original, &context('1')).unwrap();
    assert_eq!(graph.instances().len(), 2);
    assert_eq!(graph.modules().len(), 1);
    assert_eq!(
        graph.nodes()[1].instance_digest(),
        graph.nodes()[2].instance_digest()
    );
    assert_ne!(
        original.nodes()[1].files()[0].source().file(),
        original.nodes()[2].files()[0].source().file()
    );
    assert_eq!(
        graph
            .physical_nodes(graph.nodes()[1].instance_digest())
            .unwrap()
            .len(),
        2
    );
    let mut changed = inputs();
    changed[2].files[0].1 = source(
        "/2/value000.rava",
        "domain Value000\npublic def answer() ret Int =\n  return 43\n",
    );
    let changed = LocalDiscovery::from_snapshots(changed).unwrap();
    let revised = identify_local(&changed, &context('1')).unwrap();
    assert_eq!(revised.instances().len(), 3);
    assert_eq!(revised.modules().len(), 2);
    assert_eq!(
        graph.nodes()[1].instance_digest(),
        revised.nodes()[1].instance_digest()
    );
    assert_ne!(
        graph.nodes()[2].instance_digest(),
        revised.nodes()[2].instance_digest()
    );
    assert_ne!(graph.root(), revised.root());
}

#[test]
fn caller_alias_and_manifest_comment_edits_preserve_the_selected_child() {
    let make = |alias: &str, comment: &str| {
        let mut root = node(0, &[(alias.into(), 1)], 0, 0);
        root.manifest = source("/0/rava.toml", &(root.manifest.text().to_owned() + comment));
        LocalDiscovery::from_snapshots(vec![root, node(1, &[], 1, 0)]).unwrap()
    };
    let original = make("Library", "");
    let commented = make(
        "Library",
        "# A comment changes only the original manifest.\n",
    );
    let renamed = make("Values", "");
    let first = identify_local(&original, &context('1')).unwrap();
    let second = identify_local(&commented, &context('1')).unwrap();
    let third = identify_local(&renamed, &context('1')).unwrap();
    assert_ne!(
        original.nodes()[0].input_digest(),
        commented.nodes()[0].input_digest()
    );
    assert_eq!(first.root(), second.root());
    assert_ne!(first.root(), third.root());
    assert_eq!(
        first.nodes()[1].instance_digest(),
        third.nodes()[1].instance_digest()
    );
}

#[test]
fn physical_nodes_and_repeated_modules_are_counted_after_identity_deduplication() {
    let mut inputs = vec![node(
        0,
        &(1..=4)
            .map(|n| (format!("Group{n}"), n))
            .collect::<Vec<_>>(),
        0,
        0,
    )];
    for group in 0..4 {
        inputs.push(node(
            group + 1,
            &(0..64)
                .map(|n| (format!("Leaf{n:02}"), (5 + group * 64 + n) as u32))
                .collect::<Vec<_>>(),
            0,
            0,
        ));
    }
    for index in 5..261 {
        inputs.push(node(index, &[], 1, 0));
    }
    let discovery = LocalDiscovery::from_snapshots(inputs).unwrap();
    assert_eq!(discovery.nodes().len(), 261);
    let graph = identify_local(&discovery, &context('1')).unwrap();
    assert_eq!(graph.instances().len(), 3);
    assert_eq!(graph.modules().len(), 1);
    assert_eq!(
        graph
            .physical_nodes(graph.nodes()[5].instance_digest())
            .unwrap()
            .len(),
        256
    );
}

#[test]
fn exact_final_instance_and_module_boundaries_are_independent() {
    for total in [256, 257] {
        let inputs = (0..total)
            .map(|index| {
                let children = (index * 4 + 1..(index * 4 + 5).min(total))
                    .map(|child| (format!("Next{child:03}"), child as u32))
                    .collect::<Vec<_>>();
                node(index, &children, 0, index)
            })
            .collect();
        let discovery = LocalDiscovery::from_snapshots(inputs).unwrap();
        let result = identify_local(&discovery, &context('1'));
        if total == 256 {
            assert_eq!(result.unwrap().instances().len(), 256);
        } else {
            assert!(
                result.unwrap_err()[0]
                    .message
                    .contains("257 selected package instances")
            );
        }
    }
    for leaf_files in [128, 129] {
        let discovery = LocalDiscovery::from_snapshots(vec![
            node(0, &[("Library".into(), 1)], 128, 0),
            node(1, &[], leaf_files, 0),
        ])
        .unwrap();
        let result = identify_local(&discovery, &context('1'));
        if leaf_files == 128 {
            assert_eq!(result.unwrap().modules().len(), 256);
        } else {
            assert!(
                result.unwrap_err()[0]
                    .message
                    .contains("257 selected nonstandard modules")
            );
        }
    }
}

#[test]
fn selected_standard_changes_the_whole_graph_context_only_when_needed() {
    let mut leaf = node(1, &[], 0, 0);
    leaf.manifest = source(
        "/1/rava.toml",
        &(leaf.manifest.text().to_owned() + "[standard]\nmodules=['Rava.String']\n"),
    );
    let discovery =
        LocalDiscovery::from_snapshots(vec![node(0, &[("Library".into(), 1)], 0, 0), leaf])
            .unwrap();
    let first = identify_local(&discovery, &context('1')).unwrap();
    let second = identify_local(&discovery, &context('2')).unwrap();
    assert_eq!(first.standard_requirements(), ["Rava.String"]);
    assert_eq!(
        first
            .semantic_context()
            .standard_bundle_digest
            .as_ref()
            .unwrap()
            .as_str(),
        "1".repeat(64)
    );
    for index in 0..2 {
        assert_ne!(
            first.nodes()[index].instance_digest(),
            second.nodes()[index].instance_digest()
        );
    }
}

#[test]
fn borrowed_measurement_matches_canonical_escaping_and_reserves_coexisting_storage() {
    let value = serde_json::json!({"controls":"\u{0000}\u{0008}\n\r\t\u{007f}","text":"café 😀 é", "quote":"\"\\", "values":[null,true,42,-1]});
    let bytes = rava_source::canonical::encode(&value, 65536).unwrap();
    assert_eq!(
        measured_len(&value, bytes.len(), None).unwrap(),
        bytes.len()
    );
    assert!(measured_len(&value, bytes.len() - 1, None).is_err());
    let retained = MAX_METADATA_BYTES - storage::<u8>(bytes.len());
    let mut budget = LocalMetadataBudget::from_retained(retained, None).unwrap();
    assert_eq!(canonical(&value, &mut budget, None).unwrap(), bytes);
    assert_eq!(budget.used(), MAX_METADATA_BYTES);
    let mut too_small = LocalMetadataBudget::from_retained(retained + 1, None).unwrap();
    assert!(canonical(&value, &mut too_small, None).is_err());
    assert_eq!(too_small.used(), retained + 1);
}

#[test]
fn metadata_failure_preserves_the_borrowed_discovery_and_its_original_anchor() {
    let mut discovery = golden("parent");
    discovery.metadata_bytes = MAX_METADATA_BYTES - 1;
    let errors = identify_local(&discovery, &context('1')).unwrap_err();
    assert_eq!(errors[0].code, "E_LIMIT");
    assert!(
        discovery.nodes()[0]
            .manifest_source()
            .slice(errors[0].labels[0].span)
            .is_ok()
    );
    assert_eq!(discovery.metadata_bytes(), MAX_METADATA_BYTES - 1);
    assert_eq!(
        discovery.nodes()[1].input_digest(),
        &hash(&fixture("leaf-input.json"))
    );
}

// The production records are fixed borrowed shapes. This test-only adapter
// compares arbitrary nested values with the shared canonical JSON encoder.
impl Record for serde_json::Value {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), rava_source::canonical::Error> {
        use rava_source::canonical::Error;
        use serde_json::Value;
        match self {
            Value::Null => writer.bytes(b"null"),
            Value::Bool(value) => writer.bytes(if *value { b"true" } else { b"false" }),
            Value::String(value) => value.write(writer),
            Value::Number(value) => {
                if let Some(number) = value.as_u64() {
                    number.write(writer)
                } else if let Some(number) = value.as_i64() {
                    writer.bytes(b"-")?;
                    number.unsigned_abs().write(writer)
                } else {
                    Err(Error::Number)
                }
            }
            Value::Array(values) => writer.array(values),
            Value::Object(values) => {
                let mut fields: Vec<_> = values
                    .iter()
                    .map(|(key, value)| (key.as_str(), value as &dyn Record))
                    .collect();
                fields.sort_unstable_by_key(|(key, _)| *key);
                writer.object(&fields)
            }
        }
    }
}

#[test]
fn borrowed_writer_matches_shared_canonical_unicode_controls_and_integer_boundaries() {
    let mut text = String::new();
    for point in (0..=0x10ffff).step_by(257).chain(0..=255) {
        if let Some(c) = char::from_u32(point) {
            text.push(c);
        }
    }
    for value in [
        serde_json::json!({"a":text,"b":[i64::MIN,i64::MAX,u64::MAX,0,true,false,null]}),
        serde_json::json!({"a":[{"quote":"\"\\/","zero":"\u{0}","other":"\u{7f}\u{80}😀"}],"z":{}}),
    ] {
        let shared = rava_source::canonical::encode(&value, MAX_METADATA_BYTES).unwrap();
        assert_eq!(
            measured_len(&value, MAX_METADATA_BYTES, None).unwrap(),
            shared.len()
        );
        assert_eq!(
            serialized_len(&value, MAX_METADATA_BYTES, None).unwrap(),
            shared.len()
        );
        let mut budget = LocalMetadataBudget::new();
        assert_eq!(canonical(&value, &mut budget, None).unwrap(), shared);
        assert_eq!(budget.used(), storage::<u8>(shared.len()));
    }
    assert!(
        canonical(
            &serde_json::json!({"é":1}),
            &mut LocalMetadataBudget::new(),
            None
        )
        .is_err()
    );
    assert!(
        canonical(
            &serde_json::json!(0.5),
            &mut LocalMetadataBudget::new(),
            None
        )
        .is_err()
    );
}

#[test]
fn diamond_children_deduplicate_only_after_their_complete_child_bindings() {
    let make = |last_version| {
        LocalDiscovery::from_snapshots(vec![
            node(0, &[("First".into(), 1), ("Second".into(), 2)], 0, 0),
            node(1, &[("Leaf".into(), 3)], 0, 0),
            node(2, &[("Leaf".into(), 4)], 0, 0),
            node(3, &[], 1, 0),
            node(4, &[], 1, last_version),
        ])
        .unwrap()
    };
    let original = make(0);
    let graph = identify_local(&original, &context('1')).unwrap();
    assert_eq!(graph.instances().len(), 3);
    assert_eq!(
        graph.nodes()[1].instance_digest(),
        graph.nodes()[2].instance_digest()
    );
    assert_eq!(
        graph
            .physical_nodes(graph.nodes()[1].instance_digest())
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        graph
            .physical_nodes(graph.nodes()[3].instance_digest())
            .unwrap()
            .len(),
        2
    );
    let changed = make(1);
    let revised = identify_local(&changed, &context('1')).unwrap();
    assert_eq!(revised.instances().len(), 5);
    assert_eq!(
        graph.nodes()[1].instance_digest(),
        revised.nodes()[1].instance_digest()
    );
    assert_ne!(
        graph.nodes()[2].instance_digest(),
        revised.nodes()[2].instance_digest()
    );
    assert_ne!(graph.root(), revised.root());
}

#[test]
fn exact_late_metadata_boundary_preserves_original_records_and_retained_ledger() {
    let mut discovery = golden("parent");
    let initial = discovery.metadata_bytes();
    let expected = identify_local(&discovery, &context('1')).unwrap();
    let retained_growth = expected.metadata_bytes() - initial;
    // Find the exact high-water allowance with the same complete graph. The
    // failing neighbor reaches late graph admission rather than initial scratch.
    let (mut low, mut high) = (initial, MAX_METADATA_BYTES);
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        discovery.metadata_bytes = middle;
        if identify_local(&discovery, &context('1')).is_ok() {
            low = middle;
        } else {
            high = middle;
        }
    }
    discovery.metadata_bytes = low;
    let tight = identify_local(&discovery, &context('1')).unwrap();
    assert_eq!(tight.root(), expected.root());
    assert_eq!(tight.metadata_bytes() - low, retained_growth);
    discovery.metadata_bytes = high;
    let error = identify_local(&discovery, &context('1'))
        .unwrap_err()
        .remove(0);
    assert_eq!(error.code, "E_LIMIT");
    assert!(
        discovery
            .nodes()
            .iter()
            .any(|node| node.manifest_source().slice(error.labels[0].span).is_ok())
    );
    assert_eq!(
        discovery.nodes()[1].input_digest(),
        &hash(&fixture("leaf-input.json"))
    );
    assert_eq!(discovery.metadata_bytes(), high);
}

#[test]
fn owned_checked_strings_preserve_validation_and_the_admitted_allocation() {
    use crate::package::external::Alias;
    let text = "Library".to_string();
    let pointer = text.as_ptr();
    let owned = Alias::try_from(text).unwrap();
    assert_eq!(owned.as_str().as_ptr(), pointer);
    assert_eq!(Alias::parse("bad"), Alias::try_from("bad".to_string()));
    let text = "a".repeat(64);
    let pointer = text.as_ptr();
    let owned = Digest::try_from(text).unwrap();
    assert_eq!(owned.as_str().as_ptr(), pointer);
    assert_eq!(
        Digest::parse("wrong"),
        Digest::try_from("wrong".to_string())
    );
}
