use super::super::{
    graph::{LocalIdentityContext, identify_local},
    inputs::{LocalDiscovery, LocalNodeInput},
    materialized::{PhysicalSourceId, SourceRole, materialize_local},
};
use crate::{package::external::Digest, standard::StandardContext};
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};
use std::sync::Arc;
const PROJECT: &str = "[project]\nname='materialization'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
fn source(name: &str, text: &str) -> SourceSnapshot {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
        .as_ref()
        .clone()
}
fn input(path: &str, manifest: String, text: &str, edges: &[(&str, u32)]) -> LocalNodeInput {
    LocalNodeInput {
        manifest: source(&format!("/{path}/rava.toml"), &manifest),
        files: vec![(
            "main.rava".into(),
            source(&format!("/{path}/main.rava"), text),
        )],
        local_edges: edges
            .iter()
            .map(|(alias, node)| (alias.to_string(), *node))
            .collect(),
    }
}
fn captures(root_domain: &str, main: &str, right_value: i32, exports: &str) -> Arc<LocalDiscovery> {
    let root = format!(
        "{PROJECT}[modules]\n'{root_domain}'='main.rava'\n[dependencies.Left]\npath='../left'\n[dependencies.Right]\npath='../right'\n"
    );
    let leaf = format!(
        "{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=[{exports}]\n[modules]\nLibrary='main.rava'\n"
    );
    Arc::new(
        LocalDiscovery::from_snapshots(vec![
            input("root", root, main, &[("Left", 1), ("Right", 2)]),
            input(
                "left",
                leaf.clone(),
                "domain Library\npublic def answer() ret Int =\n  return 42\n",
                &[],
            ),
            input(
                "right",
                leaf,
                &format!("domain Library\npublic def answer() ret Int =\n  return {right_value}\n"),
                &[],
            ),
        ])
        .unwrap(),
    )
}
fn identify(discovery: &LocalDiscovery) -> super::super::LocalIdentityGraph {
    identify_local(
        discovery,
        &LocalIdentityContext::new(
            "0.1/M06-04-tasks",
            Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
        )
        .unwrap(),
    )
    .unwrap()
}
#[test]
fn equal_copies_share_semantics_and_keep_each_physical_import_target() {
    let discovery = captures(
        "Application",
        "domain Application\nimport Left.Library as First\nimport Right.Library as Second\ndef main() ret Int =\n  return call First.answer()\n",
        42,
        "'Library'",
    );
    let left = PhysicalSourceId::of(discovery.nodes()[1].files()[0].source());
    let right = PhysicalSourceId::of(discovery.nodes()[2].files()[0].source());
    let graph = materialize_local(
        discovery.clone(),
        identify(&discovery),
        &StandardContext::from_root("/absent-materialization-standard"),
    )
    .unwrap();
    assert_eq!(graph.modules().len(), 2);
    assert_eq!(graph.sources().len(), 3);
    assert_eq!(
        graph.source(left).unwrap().module(),
        graph.source(right).unwrap().module()
    );
    assert_eq!(graph.source(right).unwrap().representative(), left);
    assert_eq!(
        graph.source(right).unwrap().role(),
        SourceRole::LocalDependency
    );
    assert_eq!(graph.imports()[0].physical_target(), left);
    assert_eq!(graph.imports()[1].physical_target(), right);
    assert_eq!(
        graph.source(right).unwrap().snapshot().name(),
        "/right/main.rava"
    );
    let before = graph.metadata_bytes();
    for node in discovery.nodes() {
        let (input, instance) = graph.node_identity(node.id()).unwrap();
        assert_eq!(input, node.input_digest());
        assert_eq!(instance.as_str().len(), 64);
    }
    assert_eq!(
        graph.node_identity(discovery.nodes()[1].id()).unwrap().1,
        graph.node_identity(discovery.nodes()[2].id()).unwrap().1,
    );
    assert!(
        graph
            .node_identity(super::super::LocalNode(u32::MAX))
            .is_none()
    );
    assert_eq!(graph.metadata_bytes(), before);
}
#[test]
fn changed_copy_splits_owner_without_changing_other_copy() {
    let discovery = captures(
        "Application",
        "domain Application\nimport Left.Library as First\nimport Right.Library as Second\ndef main() ret Int =\n  return call Second.answer()\n",
        43,
        "'Library'",
    );
    let graph = materialize_local(
        discovery.clone(),
        identify(&discovery),
        &StandardContext::from_root("/absent-materialization-standard"),
    )
    .unwrap();
    assert_eq!(graph.modules().len(), 3);
    assert_ne!(graph.imports()[0].target(), graph.imports()[1].target());
}
#[test]
fn private_exports_and_ambiguous_own_dependency_paths_reject_at_original_import() {
    let text =
        "domain Application\nimport Left.Library as First\ndef main() ret Int =\n  return 0\n";
    let discovery = captures("Application", text, 42, "");
    let error = materialize_local(
        discovery.clone(),
        identify(&discovery),
        &StandardContext::from_root("/absent"),
    )
    .unwrap_err();
    assert_eq!(error.diagnostics[0].code, "E_IMPORT");
    let span = error.diagnostics[0].labels[0].span;
    assert_eq!(
        discovery.nodes()[0].files()[0]
            .source()
            .slice(span)
            .unwrap(),
        "Left.Library"
    );
    let ambiguous = captures(
        "Left.Library",
        &text.replace("domain Application", "domain Left.Library"),
        42,
        "'Library'",
    );
    let error = materialize_local(
        ambiguous.clone(),
        identify(&ambiguous),
        &StandardContext::from_root("/absent"),
    )
    .unwrap_err();
    assert!(error.diagnostics[0].message.contains("several"));
    assert_eq!(error.diagnostics[0].labels.len(), 3);
}
#[test]
fn capture_binding_rejects_other_original_inputs_and_incomplete_body_keeps_sources() {
    let discovery = captures(
        "Application",
        "domain Application\ndef main() ret Int =\n  return 0\n",
        42,
        "'Library'",
    );
    let another = captures(
        "Application",
        "domain Application\ndef main() ret Int =\n  return 1\n",
        42,
        "'Library'",
    );
    assert!(
        materialize_local(
            another,
            identify(&discovery),
            &StandardContext::from_root("/absent")
        )
        .is_err()
    );
    let unfinished = captures(
        "Application",
        "domain Application\nimport Left.Library as First\ndef main() ret Int =\n  return call First.answer(\n",
        42,
        "'Library'",
    );
    let graph = materialize_local(
        unfinished.clone(),
        identify(&unfinished),
        &StandardContext::from_root("/absent"),
    )
    .unwrap();
    assert_eq!(graph.sources().len(), 3);
    assert!(
        graph
            .modules()
            .iter()
            .any(|m| !m.parsed.diagnostics.is_empty())
    );
    assert_eq!(graph.imports().len(), 1);
    let main = unfinished.nodes()[0].files()[0].source();
    let route = &graph.imports()[0];
    assert_eq!(route.physical_source(), PhysicalSourceId::of(main));
    assert_eq!(
        main.slice(route.span()).unwrap(),
        "import Left.Library as First\n"
    );
    assert_eq!(
        route.physical_target(),
        PhysicalSourceId::of(unfinished.nodes()[1].files()[0].source())
    );
    let module = graph
        .modules()
        .iter()
        .find(|module| module.owner.domain() == Some("Application"))
        .unwrap();
    assert!(module.parsed.complete().is_none());
    assert_eq!(module.parsed.module.imports.len(), 1);
    assert!(!module.parsed.module.functions.is_empty());
    let ordinary = rava_syntax::parse_recovering(main);
    assert_eq!(module.parsed.diagnostics.len(), ordinary.diagnostics.len());
    for (actual, expected) in module.parsed.diagnostics.iter().zip(&ordinary.diagnostics) {
        assert_eq!(actual.code, expected.code);
        assert_eq!(actual.message, expected.message);
        assert_eq!(
            actual
                .labels
                .iter()
                .map(|label| label.span)
                .collect::<Vec<_>>(),
            expected
                .labels
                .iter()
                .map(|label| label.span)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn incomplete_body_keeps_unicode_header_routes_and_rejects_wrong_domain() {
    for (domain, accepted) in [("Application", true), ("Other", false)] {
        let text = format!(
            "# Café 😀\r\ndomain {domain}\r\nimport Left.Library as First\r\ndef main() ret Int =\r\n  return call First.answer(\r\n"
        );
        let captured = captures("Application", &text, 42, "'Library'");
        let result = materialize_local(
            captured.clone(),
            identify(&captured),
            &StandardContext::from_root("/absent"),
        );
        if accepted {
            let graph = result.unwrap();
            let main = captured.nodes()[0].files()[0].source();
            let route = &graph.imports()[0];
            assert_eq!(route.span().range().start, text.find("import").unwrap());
            assert_eq!(main.position(route.span().range().start).unwrap().line, 3);
            assert_eq!(
                main.slice(route.span()).unwrap(),
                "import Left.Library as First\r\n"
            );
            assert_eq!(route.physical_source(), PhysicalSourceId::of(main));
        } else {
            let error = result.unwrap_err();
            assert!(error.diagnostics[0].message.contains("source domain"));
        }
    }
}

fn routed_capture(next: u32, third_value: i32) -> Arc<LocalDiscovery> {
    let root = format!(
        "{PROJECT}[modules]\nApplication='main.rava'\n[dependencies.Left]\npath='../left'\n[dependencies.Right]\npath='../right'\n[dependencies.Third]\npath='../third'\n"
    );
    let leaf = format!(
        "{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='main.rava'\n"
    );
    let caller = format!("{leaf}[dependencies.Next]\npath='../right'\n");
    Arc::new(
        LocalDiscovery::from_snapshots(vec![
            input("root", root, "domain Application\ndef main() ret Int =\n  return 0\n", &[("Left",1),("Right",2),("Third",3)]),
            input("left", caller, "domain Library\nimport Next.Library as Chosen\npublic def answer() ret Int =\n  return call Chosen.answer()\n", &[("Next",next)]),
            input("right", leaf.clone(), "domain Library\npublic def answer() ret Int =\n  return 42\n", &[]),
            input("third", leaf, &format!("domain Library\npublic def answer() ret Int =\n  return {third_value}\n"), &[]),
        ]).unwrap()
    )
}

#[test]
fn unchanged_node_bytes_cannot_rebind_a_dependency_to_another_instance() {
    for third_value in [43, 42] {
        let original = routed_capture(2, third_value);
        let rerouted = routed_capture(3, third_value);
        for (a, b) in original.nodes().iter().zip(rerouted.nodes()) {
            assert_eq!(a.id(), b.id());
            assert_eq!(a.input_digest(), b.input_digest());
        }
        let route = rerouted
            .edges()
            .iter()
            .find(|edge| edge.from().number() == 1)
            .unwrap();
        assert_eq!(route.to().number(), 3);
        let binding = route.origin().span();
        let result = materialize_local(
            rerouted.clone(),
            identify(&original),
            &StandardContext::from_root("/absent"),
        );
        if third_value == 43 {
            let error = result.unwrap_err();
            assert!(error.diagnostics[0].message.contains("dependency route"));
            assert_eq!(error.diagnostics[0].labels[0].span, binding);
            assert!(
                error
                    .sources
                    .iter()
                    .any(|source| source.slice(binding).is_ok())
            );
        } else {
            let graph = result.unwrap();
            let caller = PhysicalSourceId::of(rerouted.nodes()[1].files()[0].source());
            let target = PhysicalSourceId::of(rerouted.nodes()[3].files()[0].source());
            let imported = graph
                .imports()
                .iter()
                .find(|import| import.physical_source() == caller)
                .unwrap();
            assert_eq!(imported.physical_target(), target);
            assert_eq!(imported.target(), graph.source(target).unwrap().module());
        }
    }
}

#[path = "physical_projection.rs"]
mod physical_projection;
