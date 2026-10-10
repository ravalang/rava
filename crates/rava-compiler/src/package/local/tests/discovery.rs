use super::{capture, inputs::LocalMetadataBudget, revalidate};
use crate::package::{Package, external};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        Self::under(&std::env::temp_dir())
    }
    fn under(parent: &std::path::Path) -> Self {
        let path = parent.join(format!(
            "rava-local-capture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn put(&self, path: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }
    fn package(&self, directory: &str, package: bool, dependencies: &[(&str, &str)]) -> PathBuf {
        let mut manifest = manifest(package);
        manifest.push_str("\n[modules]\nValues = \"values.rava\"\n");
        for (alias, path) in dependencies {
            manifest.push_str(&format!("\n[dependencies.{alias}]\npath = \"{path}\"\n"));
        }
        self.put(
            &format!("{directory}/values.rava"),
            "domain Values\npublic def answer() ret Int =\n  return 42\n",
        );
        self.put(&format!("{directory}/rava.toml"), manifest)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn manifest(package: bool) -> String {
    let mut value = "[project]\nname = \"capture fixture\"\nlanguage = \"0.0.1\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n\n[grants]\n".to_string();
    if package {
        value.push_str(
            "\n[package]\nname = \"values\"\nversion = \"1.0.0\"\nexports = [\"Values\"]\n",
        );
    }
    value
}

#[test]
fn captures_bfs_diamond_and_keeps_every_locator() {
    let fixture = Fixture::new();
    fixture.package("leaf", true, &[]);
    fixture.package("middle", true, &[("Leaf", "../leaf/rava.toml")]);
    let root = fixture.package(
        "app",
        false,
        &[
            ("Middle", "../middle/rava.toml"),
            ("First", "../leaf/rava.toml"),
        ],
    );
    let graph = capture(&root).unwrap();
    assert_eq!(graph.nodes().len(), 3);
    assert_eq!(
        graph
            .edges()
            .iter()
            .map(|edge| (
                edge.from().number(),
                edge.alias().as_str(),
                edge.to().number()
            ))
            .collect::<Vec<_>>(),
        vec![(0, "First", 1), (0, "Middle", 2), (2, "Leaf", 1)]
    );
    assert_eq!(graph.locators.len(), 4);
    revalidate(&graph).unwrap();
    assert!(
        Package::load(&root).is_err(),
        "public graph guard is still active"
    );
}

#[test]
fn equal_copies_keep_distinct_physical_sources_and_original_bytes() {
    let fixture = Fixture::new();
    fixture.package("one", true, &[]);
    fixture.package("two", true, &[]);
    let root = fixture.package(
        "app",
        false,
        &[("One", "../one/rava.toml"), ("Two", "../two/rava.toml")],
    );
    let graph = capture(&root).unwrap();
    let one = &graph.nodes()[1];
    let two = &graph.nodes()[2];
    assert_eq!(one.input_digest(), two.input_digest());
    assert_eq!(one.files()[0].digest(), two.files()[0].digest());
    assert_ne!(
        one.files()[0].source().file(),
        two.files()[0].source().file()
    );
    fixture.put("two/values.rava", "changed\n");
    assert!(revalidate(&graph).is_err());
    assert!(two.files()[0].source().text().contains("return 42"));
}

#[test]
fn revalidates_alias_root_bindings_even_when_the_node_is_shared() {
    let fixture = Fixture::new();
    fixture.package("leaf", true, &[]);
    fixture.package("other", true, &[]);
    symlink("leaf", fixture.0.join("alias")).unwrap();
    let root = fixture.package(
        "app",
        false,
        &[
            ("First", "../leaf/rava.toml"),
            ("Second", "../alias/rava.toml"),
        ],
    );
    let graph = capture(&root).unwrap();
    assert_eq!(graph.nodes().len(), 2);
    assert_eq!(graph.locators.len(), 3);
    fs::remove_file(fixture.0.join("alias")).unwrap();
    symlink("other", fixture.0.join("alias")).unwrap();
    assert!(revalidate(&graph).is_err());
}

#[test]
fn refuses_equal_byte_inode_replacement_and_vanished_root() {
    let fixture = Fixture::new();
    let root = fixture.package("app", false, &[]);
    let graph = capture(&root).unwrap();
    let bytes = fs::read(fixture.0.join("app/values.rava")).unwrap();
    fixture.put("replacement", bytes);
    fs::rename(
        fixture.0.join("replacement"),
        fixture.0.join("app/values.rava"),
    )
    .unwrap();
    assert!(revalidate(&graph).is_err());
    let graph = capture(&root).unwrap();
    fs::rename(fixture.0.join("app"), fixture.0.join("moved")).unwrap();
    assert!(revalidate(&graph).is_err());
}

#[test]
fn failures_retain_original_unicode_crlf_manifest_coordinates() {
    let fixture = Fixture::new();
    fixture.package("app", false, &[]);
    let text =
        format!("{}\n[modules]\nValues = \"café.rava\"\n", manifest(false)).replace('\n', "\r\n");
    let root = fixture.put("app/rava.toml", &text);
    let error = capture(&root).unwrap_err();
    let diagnostic = &error.diagnostics[0];
    let span = diagnostic.labels[0].span;
    let original = error
        .sources
        .iter()
        .find(|source| source.file() == span.file() && source.revision() == span.revision())
        .unwrap();
    assert_eq!(original.text(), text);
    assert!(original.slice(span).unwrap().contains("café.rava"));
    assert!(original.position(span.range().start).is_ok());
}

#[test]
fn rejects_source_links_execution_bits_and_special_files() {
    let identity = |metadata: &fs::Metadata| {
        (
            metadata.dev(),
            metadata.ino(),
            metadata.mode(),
            metadata.nlink(),
            metadata.size(),
            metadata.mtime(),
            metadata.mtime_nsec(),
        )
    };
    for kind in [
        "symlink",
        "hardlink",
        "executable",
        "directory",
        "socket",
        "fifo",
    ] {
        // Darwin's per-user temporary directory can exceed sockaddr_un's path
        // bound once the fixture suffix is added. Keep this socket path short.
        let fixture = Fixture::under(std::path::Path::new("/tmp"));
        let root = fixture.package("app", false, &[]);
        let source = fixture.0.join("app/values.rava");
        fs::remove_file(&source).unwrap();
        match kind {
            "symlink" => {
                fixture.put("target", "source");
                symlink("../target", &source).unwrap();
            }
            "hardlink" => {
                fixture.put("target", "source");
                fs::hard_link(fixture.0.join("target"), &source).unwrap();
            }
            "executable" => {
                fs::write(&source, "source").unwrap();
                fs::set_permissions(&source, fs::Permissions::from_mode(0o755)).unwrap();
            }
            "directory" => fs::create_dir(&source).unwrap(),
            "socket" => {
                let _listener = std::os::unix::net::UnixListener::bind(&source).unwrap();
            }
            "fifo" => assert!(
                std::process::Command::new("mkfifo")
                    .arg(&source)
                    .status()
                    .unwrap()
                    .success()
            ),
            _ => unreachable!(),
        }
        let before = fs::symlink_metadata(&source).unwrap();
        let original_manifest = fs::read(&root).unwrap();
        let original_link = before
            .file_type()
            .is_symlink()
            .then(|| fs::read_link(&source).unwrap());
        let original_bytes = before.is_file().then(|| fs::read(&source).unwrap());
        let target = fixture.0.join("target");
        let target_bytes = target.exists().then(|| fs::read(&target).unwrap());
        assert!(capture(&root).is_err(), "{kind}");
        assert_eq!(
            identity(&fs::symlink_metadata(&source).unwrap()),
            identity(&before),
            "{kind}"
        );
        assert_eq!(fs::read(&root).unwrap(), original_manifest, "{kind}");
        if let Some(original) = original_link {
            assert_eq!(fs::read_link(&source).unwrap(), original, "{kind}");
        }
        if let Some(original) = original_bytes {
            assert_eq!(fs::read(&source).unwrap(), original, "{kind}");
        }
        if let Some(original) = target_bytes {
            assert_eq!(fs::read(&target).unwrap(), original, "{kind}");
        }
    }
}

#[test]
fn capture_ignores_unmapped_malformed_and_special_inputs() {
    let fixture = Fixture::new();
    let root = fixture.package("app", false, &[]);
    let poison = fixture.put("app/unmapped.rava", [0xff, 0xfe, 0x00]);
    fs::set_permissions(&poison, fs::Permissions::from_mode(0o755)).unwrap();
    let link = fixture.0.join("app/unmapped-link.rava");
    symlink("missing-target", &link).unwrap();
    let fifo = fixture.0.join("app/unmapped-pipe.rava");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let manifest = fs::read(&root).unwrap();
    let mapped = fs::read(fixture.0.join("app/values.rava")).unwrap();
    let graph = capture(&root).unwrap();
    assert_eq!(graph.nodes().len(), 1);
    assert_eq!(graph.nodes()[0].files().len(), 1);
    assert_eq!(graph.nodes()[0].files()[0].path().as_str(), "values.rava");
    assert_eq!(fs::read(&root).unwrap(), manifest);
    assert_eq!(fs::read(fixture.0.join("app/values.rava")).unwrap(), mapped);
    assert_eq!(fs::read(&poison).unwrap(), [0xff, 0xfe, 0x00]);
    assert_eq!(fs::symlink_metadata(&poison).unwrap().mode() & 0o777, 0o755);
    assert_eq!(
        fs::read_link(&link).unwrap(),
        PathBuf::from("missing-target")
    );
    use std::os::unix::fs::FileTypeExt;
    assert!(fs::symlink_metadata(&fifo).unwrap().file_type().is_fifo());
}

#[test]
fn rejects_manifest_links_and_symlinks_below_a_selected_root() {
    let fixture = Fixture::new();
    let root = fixture.package("app", false, &[]);
    fs::rename(&root, fixture.0.join("original.toml")).unwrap();
    symlink("../original.toml", &root).unwrap();
    assert!(capture(&root).is_err());
    fs::remove_file(&root).unwrap();
    let root = fixture.put(
        "app/rava.toml",
        format!(
            "{}\n[modules]\nValues = \"alias/values.rava\"\n",
            manifest(false)
        ),
    );
    fixture.put("outside/values.rava", "domain Values\n");
    symlink("../outside", fixture.0.join("app/alias")).unwrap();
    assert!(capture(&root).is_err());
}

#[test]
fn rejects_cycles_missing_dependency_metadata_and_dependency_adapters() {
    let fixture = Fixture::new();
    let root = fixture.package("app", false, &[("Library", "../library/rava.toml")]);
    fixture.package("library", true, &[("Back", "../app/rava.toml")]);
    assert!(
        capture(&root).unwrap_err().diagnostics[0]
            .message
            .contains("acyclic")
    );
    fixture.package("library", false, &[]);
    assert!(
        capture(&root).unwrap_err().diagnostics[0]
            .message
            .contains("package")
    );
    let library = fixture.package("library", true, &[]);
    let mut text = fs::read_to_string(&library).unwrap();
    text.push_str("\n[adapters]\n");
    fs::write(&library, text).unwrap();
    assert!(
        capture(&root).unwrap_err().diagnostics[0]
            .message
            .contains("adapter")
    );
}

#[test]
fn depth_and_original_byte_limits_are_checked_before_unbounded_work() {
    let fixture = Fixture::new();
    for index in 0..external::MAX_DEPTH {
        let deps = if index + 1 < external::MAX_DEPTH {
            vec![("Next", format!("../p{}/rava.toml", index + 1))]
        } else {
            vec![]
        };
        fixture.package(
            &format!("p{index}"),
            index != 0,
            &deps
                .iter()
                .map(|(alias, path)| (*alias, path.as_str()))
                .collect::<Vec<_>>(),
        );
    }
    let root = fixture.0.join("p0/rava.toml");
    assert!(capture(&root).is_ok());
    fixture.package(
        &format!("p{}", external::MAX_DEPTH - 1),
        true,
        &[("Next", "../too-deep/rava.toml")],
    );
    fixture.package("too-deep", true, &[]);
    assert!(
        capture(&root).unwrap_err().diagnostics[0]
            .message
            .contains("depth")
    );
    let root = fixture.package("oversized", false, &[]);
    fs::OpenOptions::new()
        .write(true)
        .open(&root)
        .unwrap()
        .set_len(external::MAX_MANIFEST_BYTES as u64 + 1)
        .unwrap();
    assert_eq!(capture(&root).unwrap_err().diagnostics[0].code, "E_LIMIT");
    let root = fixture.package("oversized", false, &[]);
    fs::OpenOptions::new()
        .write(true)
        .open(root.parent().unwrap().join("values.rava"))
        .unwrap()
        .set_len(crate::package::MAX_PACKAGE_BYTES as u64 + 1)
        .unwrap();
    assert_eq!(capture(&root).unwrap_err().diagnostics[0].code, "E_LIMIT");
}

#[test]
fn metadata_budget_counts_transients_before_retention() {
    let mut budget = LocalMetadataBudget::new();
    budget.reserve(external::MAX_METADATA_BYTES, None).unwrap();
    assert_eq!(budget.remaining(), 0);
    assert!(budget.reserve(1, None).is_err());
    assert!(budget.reserve(usize::MAX, None).is_err());
    budget.release(7);
    budget.reserve(7, None).unwrap();
    assert_eq!(budget.used(), external::MAX_METADATA_BYTES);
}

#[test]
fn capture_accepts_empty_root_and_rejects_path_aliases() {
    let fixture = Fixture::new();
    let root = fixture.put("rava.toml", manifest(false));
    assert!(capture(&root).unwrap().nodes()[0].files().is_empty());
    for path in [
        "../escape.rava",
        "./values.rava",
        "nested//values.rava",
        "nested/../values.rava",
        "/absolute.rava",
    ] {
        fixture.put(
            "rava.toml",
            format!("{}\n[modules]\nValues = {path:?}\n", manifest(false)),
        );
        assert!(capture(&root).is_err(), "{path}");
    }
}

#[test]
fn retained_manifest_records_are_admitted_before_source_discovery() {
    use super::{accounting, inputs::LocalNode};
    use rava_source::{SourceLimit, SourceStore};
    let source = SourceStore::default()
        .add(
            "ledger.toml",
            manifest(false).as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let mut complete = LocalMetadataBudget::new();
    accounting::manifest(LocalNode(0), &source, &mut complete).unwrap();
    let admitted = complete.used();
    assert!(admitted > std::mem::size_of::<crate::package::manifest::Manifest>());
    let mut exact =
        LocalMetadataBudget::from_retained(external::MAX_METADATA_BYTES - admitted, None).unwrap();
    accounting::manifest(LocalNode(0), &source, &mut exact).unwrap();
    assert_eq!(exact.remaining(), 0);
    let mut short =
        LocalMetadataBudget::from_retained(external::MAX_METADATA_BYTES - admitted + 1, None)
            .unwrap();
    let error = accounting::manifest(LocalNode(0), &source, &mut short).unwrap_err();
    assert_eq!(error.code, "E_LIMIT");
    assert!(
        error
            .labels
            .iter()
            .all(|label| label.span.file() == source.file())
    );
}

#[test]
fn edge_validation_charges_its_full_simultaneous_workspace() {
    use super::inputs::checked_edges;
    let fixture = Fixture::new();
    fixture.package("leaf", true, &[]);
    let root = fixture.package("app", false, &[("Leaf", "../leaf/rava.toml")]);
    let graph = capture(&root).unwrap();
    let maps = [vec![("Leaf".into(), 1)], vec![]];
    let mut short =
        LocalMetadataBudget::from_retained(external::MAX_METADATA_BYTES - 1, None).unwrap();
    let before = short.used();
    assert_eq!(
        checked_edges(graph.nodes(), &maps, &mut short)
            .unwrap_err()
            .code,
        "E_LIMIT"
    );
    assert_eq!(
        short.used(),
        before,
        "workspace admission fails before retaining edges"
    );
    let mut roomy = LocalMetadataBudget::new();
    let edges = checked_edges(graph.nodes(), &maps, &mut roomy).unwrap();
    let expected = std::mem::size_of::<Vec<super::CapturedLocalEdge>>()
        + std::mem::size_of::<super::CapturedLocalEdge>()
        + super::inputs::canonical_string_bytes("Leaf");
    assert_eq!(
        roomy.used(),
        expected,
        "temporary graph vectors are released"
    );
    assert_eq!(edges.len(), 1);
}

#[test]
fn rejects_the_4097th_traversed_dependency_after_a_large_valid_prefix() {
    let fixture = Fixture::new();
    fixture.package("leaf", true, &[]);
    let aliases: Vec<_> = (0..64).map(|i| format!("Copy{i:02}")).collect();
    let leaf_edges: Vec<_> = aliases
        .iter()
        .map(|alias| (alias.as_str(), "../leaf/rava.toml"))
        .collect();
    let mut roots = Vec::new();
    for i in 0..64 {
        let name = format!("branch{i:02}");
        fixture.package(&name, true, &leaf_edges);
        roots.push((format!("Branch{i:02}"), format!("../{name}/rava.toml")));
    }
    let root_edges: Vec<_> = roots
        .iter()
        .map(|(alias, path)| (alias.as_str(), path.as_str()))
        .collect();
    let root = fixture.package("app", false, &root_edges);
    let failure = capture(&root).unwrap_err();
    assert_eq!(failure.diagnostics[0].code, "E_LIMIT");
    assert!(failure.diagnostics[0].message.contains("4096"));
    assert!(
        failure.sources.len() > 100,
        "retains the successfully captured prefix"
    );
    let span = failure.diagnostics[0]
        .labels
        .iter()
        .find(|label| label.primary)
        .unwrap()
        .span;
    assert!(
        failure
            .sources
            .iter()
            .any(|source| source.file() == span.file())
    );
}

#[test]
fn parser_input_boundary_accepts_a_full_sized_comment_heavy_manifest() {
    let fixture = Fixture::new();
    let mut text = manifest(false);
    text.push_str("\n#");
    text.extend(std::iter::repeat_n(
        'x',
        external::MAX_MANIFEST_BYTES - text.len(),
    ));
    let root = fixture.put("app/rava.toml", &text);
    let graph = capture(&root).unwrap();
    assert_eq!(graph.nodes()[0].manifest_source().text(), text);
    assert!(graph.metadata_bytes() > text.len());
    assert!(graph.metadata_bytes() < external::MAX_METADATA_BYTES);
}

#[test]
fn capture_releases_auxiliary_records_before_late_identity_admission() {
    use super::{LocalIdentityContext, identify_local};
    let fixture = Fixture::new();
    fixture.package("leaf", true, &[]);
    let root = fixture.package(
        "app",
        false,
        &[
            ("First", "../leaf/rava.toml"),
            ("Second", "../leaf/rava.toml"),
        ],
    );
    let (before, auxiliary) = super::discovery::capture_accounting(&root);
    assert!(auxiliary > 0);
    let mut discovery = capture(&root).unwrap();
    assert_eq!(discovery.metadata_bytes(), before - auxiliary);
    let context = LocalIdentityContext::new(
        "0.1/M06-04-tasks",
        external::Digest::parse(&"1".repeat(64)).unwrap(),
    )
    .unwrap();
    let original = identify_local(&discovery, &context).unwrap();
    let mut low = 0;
    let mut high = external::MAX_METADATA_BYTES - discovery.metadata_bytes();
    while low < high {
        let available = low + (high - low) / 2;
        discovery.metadata_bytes = external::MAX_METADATA_BYTES - available;
        if identify_local(&discovery, &context).is_ok() {
            high = available;
        } else {
            low = available + 1;
        }
    }
    discovery.metadata_bytes = external::MAX_METADATA_BYTES - low;
    let exact = identify_local(&discovery, &context).unwrap();
    assert_eq!(exact.root(), original.root());
    assert!(exact.metadata_bytes() <= external::MAX_METADATA_BYTES);
    discovery.metadata_bytes += 1;
    assert_eq!(
        identify_local(&discovery, &context).unwrap_err()[0].code,
        "E_LIMIT"
    );
}

#[test]
fn source_path_growth_is_retained_once_per_owning_record() {
    fn varying_storage(graph: &super::LocalDiscovery) -> usize {
        let node = &graph.nodes()[0];
        let mut budget = LocalMetadataBudget::new();
        super::accounting::manifest(node.id(), node.manifest_source(), &mut budget).unwrap();
        let physical = node.physical.as_ref().unwrap();
        let observed = |metadata| {
            super::filesystem::observation_bytes(metadata, external::MAX_METADATA_BYTES, None)
                .unwrap()
        };
        budget.used()
            + node.manifest_source().text().len()
            + super::inputs::snapshot_metadata(node.manifest_source())
            + 2 * observed(&physical.root_metadata)
            + 2 * observed(&physical.manifest.metadata)
            + node
                .files()
                .iter()
                .map(|file| {
                    super::inputs::canonical_string_bytes(file.path().as_str())
                        + super::inputs::snapshot_metadata(file.source())
                        + observed(&file.physical.as_ref().unwrap().metadata)
                })
                .sum::<usize>()
    }
    for count in [1, 8] {
        let fixture = Fixture::new();
        let mut captures = Vec::new();
        for prefix in ["", "a-longer-path-component/another-component/"] {
            let mut text = manifest(false);
            text.push_str("\n[modules]\n");
            for index in 0..count {
                let relative = format!("{prefix}source{index}.rava");
                text.push_str(&format!("Module{index} = \"{relative}\"\n"));
                fixture.put(
                    &format!("app/{relative}"),
                    format!("domain Module{index}\n"),
                );
            }
            let root = fixture.put("app/rava.toml", text);
            captures.push(capture(&root).unwrap());
        }
        let short = &captures[0];
        let long = &captures[1];
        assert_eq!(
            long.metadata_bytes() - varying_storage(long),
            short.metadata_bytes() - varying_storage(short),
            "only retained manifest/source/observation records grow for {count} sources"
        );
    }
}

#[test]
fn snapshot_reservation_transfer_is_atomic_at_the_metadata_boundary() {
    let mut budget =
        LocalMetadataBudget::from_retained(external::MAX_METADATA_BYTES, None).unwrap();
    budget.transfer(64, 64, None).unwrap();
    assert_eq!(budget.remaining(), 0);
    assert_eq!(budget.transfer(64, 65, None).unwrap_err().code, "E_LIMIT");
    assert_eq!(
        budget.remaining(),
        0,
        "failed transfer retains the original admission"
    );
    budget.transfer(64, 63, None).unwrap();
    assert_eq!(budget.remaining(), 1);
}
