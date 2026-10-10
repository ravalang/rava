use super::*;
use crate::configuration_fixture;
use crate::package::{Package, local::snapshots::SnapshotNodeInput};
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};
use serde_json::{Value, json};
use std::sync::Arc;
#[path = "restored_tests.rs"]
mod restoration;
const PROJECT: &str = "[project]\nname='Café 🌱'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
fn source(name: &str, text: &str) -> SourceSnapshot {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
        .as_ref()
        .clone()
}
fn configuration() -> Arc<CheckedConfiguration> {
    Arc::new(configuration_fixture::configuration(crate::package::hash))
}
fn package(
    root: &str,
    value: u32,
    comment: &str,
    copies: bool,
    configuration: Arc<CheckedConfiguration>,
) -> Package {
    let deps = if copies {
        "[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n"
    } else {
        ""
    };
    let mut nodes = vec![SnapshotNodeInput {
        manifest: source(
            &format!("{root}/app/rava.toml"),
            &format!("{PROJECT}{comment}[modules]\nApp='main.rava'\n{deps}"),
        ),
        files: vec![(
            "main.rava".into(),
            source(
                &format!("{root}/app/main.rava"),
                &format!("domain App\n# café \\\" 🌱\ndef main() ret Int =\n  return {value}\n"),
            ),
        )],
        local_edges: if copies {
            vec![("Left".into(), 1), ("Right".into(), 2)]
        } else {
            vec![]
        },
    }];
    if copies {
        for dir in ["left", "right"] {
            nodes.push(SnapshotNodeInput{
        manifest:source(&format!("{root}/{dir}/rava.toml"),&format!("{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n")),
        files:vec![("library.rava".into(),source(&format!("{root}/{dir}/library.rava"),"domain Library\npublic def answer() ret Int =\n  return 7\n"))],local_edges:vec![]
    });
        }
    }
    Package::from_immutable_inputs(nodes, vec![], configuration, 0).unwrap()
}
fn graph(p: &Package) -> &CheckedSourceGraph {
    p.resolved_sources().unwrap()
}
fn fresh(p: &Package) -> CheckedLocalEnvelope<'_> {
    LocalSelection::begin(p.configuration().unwrap(), None)
        .unwrap()
        .finish(graph(p), MAX_METADATA_BYTES)
        .unwrap()
}
fn encoded(v: &Value) -> Vec<u8> {
    rava_source::canonical::encode(v, MAX_WIRE).unwrap()
}
fn request_fixture(p: &Package, previous: Value) -> Value {
    let g = graph(p);
    let c = p.configuration().unwrap();
    let nodes=g.discovery().nodes().iter().map(|n|json!({
        "node":n.id().number(),"input_digest":n.input_digest().as_str(),"manifest":n.manifest_source().text(),
        "files":n.files().iter().map(|f|json!({"path":f.path().as_str(),"length":f.length(),"digest":f.digest().as_str()})).collect::<Vec<_>>(),
        "local_edges":g.discovery().edges().iter().filter(|e|e.from()==n.id()).map(|e|json!({"alias":e.alias().as_str(),"node":e.to().number()})).collect::<Vec<_>>()
    })).collect::<Vec<_>>();
    json!({"schema":"rava.resolve-request","version":1,"value":{
        "compatibility":[],"context":{"language_profile":c.record().language_profile,"expected_standard_bundle_digest":c.record().expected_standard_bundle_digest.as_str()},
        "local_snapshots":nodes,"previous":previous,"root_manifest_digest":crate::package::hash(g.discovery().nodes()[0].manifest_source().text().as_bytes()),
        "selected_build_configuration_digest":c.digest().as_str(),"selection":{"kind":if previous.is_null(){"fresh"}else{"retain"}},"sources":[]
    }})
}
fn graph_fixture(p: &Package, request: &str) -> Value {
    let g = graph(p);
    let instances=g.instances().instances().iter().map(|(digest,i)|{
        let Instance::Local{local_content_digest,semantic_context,dependencies}=i else {panic!("local fixture")};
        json!({"digest":digest.as_str(),"kind":"local","local_content_digest":local_content_digest.as_str(),"semantic_context":{"language_profile":semantic_context.language_profile,"standard_bundle_digest":semantic_context.standard_bundle_digest.as_ref().map(Digest::as_str)},"dependencies":dependencies.iter().map(|d|json!({"alias":d.alias.as_str(),"instance":d.instance.as_str()})).collect::<Vec<_>>()})
    }).collect::<Vec<_>>();
    let modules = g
        .instances()
        .modules()
        .iter()
        .map(|m| {
            let crate::package::external::ModuleOwner::Local { instance } = &m.owner else {
                panic!("local")
            };
            json!({"domain":m.domain,"owner":{"kind":"local","instance":instance.as_str()}})
        })
        .collect::<Vec<_>>();
    json!({"schema":"rava.resolved-graph","version":1,"instances":instances,"modules":modules,"request_digest":request,"root":g.instances().root().as_str(),"standard_requirements":g.standard_requirements(),"publications":[],"source_observations":[],"selected_build_configuration_digest":p.configuration().unwrap().digest().as_str()})
}
#[test]
fn exact_wire_and_hash_preimages_preserve_original_unicode_and_physical_copies() {
    let p = package(
        "/envelope",
        42,
        "# original \\\" ☕\n",
        true,
        configuration(),
    );
    let e = fresh(&p);
    let request = encoded(&request_fixture(&p, Value::Null));
    assert_eq!(e.request_bytes(), request);
    assert_eq!(e.request_digest().as_str(), crate::package::hash(&request));
    let wire = graph_fixture(&p, e.request_digest().as_str());
    assert_eq!(e.graph_bytes(), encoded(&wire));
    let mut payload = wire;
    payload.as_object_mut().unwrap().remove("schema");
    payload.as_object_mut().unwrap().remove("version");
    assert_eq!(
        e.graph_identity_bytes(),
        encoded(&json!({"schema":"rava.resolved-graph","version":1,"value":payload}))
    );
    assert_eq!(
        e.graph_digest().as_str(),
        crate::package::hash(e.graph_identity_bytes())
    );
    assert_eq!(e.source_graph().discovery().nodes().len(), 3);
    assert_eq!(e.source_graph().instances().instances().len(), 2);
    assert!(std::ptr::eq(
        e.configuration(),
        p.configuration().unwrap().as_ref()
    ));
    let moved = package(
        "/different/place",
        42,
        "# original \\\" ☕\n",
        true,
        p.configuration().unwrap().clone(),
    );
    assert_eq!(fresh(&moved).request_bytes(), e.request_bytes());
    assert_eq!(fresh(&moved).graph_bytes(), e.graph_bytes());
}
#[test]
fn retain_and_repeated_checks_preserve_stored_request_identity() {
    let c = configuration();
    let old = package("/old", 41, "", true, c.clone());
    let old_envelope = fresh(&old);
    let prior = CheckedPriorLocalGraph::admit(
        graph(&old),
        &c,
        old_envelope.graph_bytes(),
        MAX_METADATA_BYTES,
    )
    .unwrap();
    assert!(std::ptr::eq(prior.source_graph(), graph(&old)));
    assert!(std::ptr::eq(prior.configuration(), c.as_ref()));
    let current = package("/now", 42, "# changed\n", true, c.clone());
    let e = LocalSelection::begin(&c, Some(&prior))
        .unwrap()
        .finish(graph(&current), MAX_METADATA_BYTES)
        .unwrap();
    assert_ne!(e.request_digest(), old_envelope.request_digest());
    assert_eq!(
        e.request_bytes(),
        encoded(&request_fixture(
            &current,
            serde_json::from_slice(prior.graph_bytes()).unwrap()
        ))
    );
    for _ in 0..3 {
        let restored = CheckedLocalEnvelope::verify_stored(
            graph(&current),
            &c,
            e.request_bytes(),
            e.graph_bytes(),
            Some(&prior),
            MAX_METADATA_BYTES,
        )
        .unwrap();
        assert_eq!(restored.request_digest(), e.request_digest());
        assert_eq!(restored.graph_digest(), e.graph_digest());
        assert_eq!(
            restored.request_bytes().as_ptr(),
            e.request_bytes().as_ptr()
        );
    }
    assert!(
        CheckedLocalEnvelope::verify_stored(
            graph(&current),
            &c,
            e.request_bytes(),
            e.graph_bytes(),
            None,
            MAX_METADATA_BYTES
        )
        .is_err()
    );
}
#[test]
fn stale_originals_prior_semantics_and_substituted_preimages_reject() {
    let c = configuration();
    let p = package("/old", 42, "", true, c.clone());
    let e = fresh(&p);
    for (value, comment) in [(43, ""), (42, "# comment changes original inputs\n")] {
        let changed = package("/old", value, comment, true, c.clone());
        let error = CheckedLocalEnvelope::verify_stored(
            graph(&changed),
            &c,
            e.request_bytes(),
            e.graph_bytes(),
            None,
            MAX_METADATA_BYTES,
        )
        .err()
        .unwrap();
        assert_eq!(
            error.labels.first().map(|label| label.span),
            if value != 42 {
                graph(&changed).discovery().nodes()[0].files()[0]
                    .source()
                    .span(0..0)
                    .ok()
            } else {
                anchor(graph(&changed))
            }
        );
        if value != 42 {
            assert!(
                CheckedPriorLocalGraph::admit(
                    graph(&changed),
                    &c,
                    e.graph_bytes(),
                    MAX_METADATA_BYTES
                )
                .is_err()
            );
        }
    }
    let mut v: Value = serde_json::from_slice(e.graph_bytes()).unwrap();
    v["root"] = "0".repeat(64).into();
    assert_eq!(v["request_digest"], e.request_digest().as_str());
    assert!(
        CheckedPriorLocalGraph::admit(graph(&p), &c, &encoded(&v), MAX_METADATA_BYTES).is_err()
    );
    let newer = c
        .catalog()
        .select(
            rava_source::configuration::ConfigurationSelection {
                root_configuration: None,
                root_features: &[],
                target: &c.record().target,
                profile: rava_source::configuration::BuildProfile::Release,
            },
            MAX_METADATA_BYTES,
        )
        .unwrap();
    assert!(
        CheckedLocalEnvelope::verify_stored(
            graph(&p),
            &newer,
            e.request_bytes(),
            e.graph_bytes(),
            None,
            MAX_METADATA_BYTES
        )
        .is_err()
    );
}
#[test]
fn closed_canonical_records_and_selection_bindings_reject_mutations() {
    let p = package("/p", 42, "", false, configuration());
    let c = p.configuration().unwrap();
    let e = fresh(&p);
    for kind in 0..7 {
        let mut request: Value = serde_json::from_slice(e.request_bytes()).unwrap();
        match kind {
            0 => request["extra"] = json!(true),
            1 => request["value"]["selection"]["kind"] = json!("retain"),
            2 => request["value"]["root_manifest_digest"] = json!("0".repeat(64)),
            3 => request["value"]["local_snapshots"][0]["manifest"] = json!("other"),
            4 => request["value"]["sources"] = json!([{}]),
            5 => request["value"]["selection"] = json!({"kind":"update","packages":[]}),
            6 => request["value"]["previous"] = serde_json::from_slice(e.graph_bytes()).unwrap(),
            _ => unreachable!(),
        }
        assert!(
            CheckedLocalEnvelope::verify_stored(
                graph(&p),
                c,
                &encoded(&request),
                e.graph_bytes(),
                None,
                MAX_METADATA_BYTES
            )
            .is_err(),
            "case {kind}"
        );
    }
    let mut bad = e.request_bytes().to_vec();
    bad.pop();
    assert!(
        CheckedLocalEnvelope::verify_stored(
            graph(&p),
            c,
            &bad,
            e.graph_bytes(),
            None,
            MAX_METADATA_BYTES
        )
        .is_err()
    );
    let duplicate=b"{\"schema\":\"rava.resolve-request\",\"schema\":\"rava.resolve-request\",\"value\":{},\"version\":1}\n";
    assert!(
        CheckedLocalEnvelope::verify_stored(
            graph(&p),
            c,
            duplicate,
            e.graph_bytes(),
            None,
            MAX_METADATA_BYTES
        )
        .is_err()
    );
    let mut wire: Value = serde_json::from_slice(e.graph_bytes()).unwrap();
    wire["instances"][0]["kind"] = json!("published");
    assert!(
        CheckedLocalEnvelope::verify_stored(
            graph(&p),
            c,
            e.request_bytes(),
            &encoded(&wire),
            None,
            MAX_METADATA_BYTES
        )
        .is_err()
    );
}
#[test]
fn fresh_and_stored_admission_enforce_exact_construction_peaks() {
    let p = package("/p", 42, "", true, configuration());
    let c = p.configuration().unwrap();
    let e = fresh(&p);
    for stored in [false, true] {
        let run = |limit| {
            if stored {
                CheckedLocalEnvelope::verify_stored(
                    graph(&p),
                    c,
                    e.request_bytes(),
                    e.graph_bytes(),
                    None,
                    limit,
                )
            } else {
                LocalSelection::begin(c, None)
                    .unwrap()
                    .finish(graph(&p), limit)
            }
        };
        let (mut low, mut high) = (0, MAX_METADATA_BYTES);
        while low < high {
            let mid = low + (high - low) / 2;
            if run(mid).is_ok() {
                high = mid
            } else {
                low = mid + 1
            }
        }
        let accepted = run(low).unwrap();
        assert!(accepted.metadata_bytes() <= low);
        assert!(run(low - 1).is_err());
        assert!(run(0).is_err());
        assert!(run(usize::MAX).is_ok());
    }
}
