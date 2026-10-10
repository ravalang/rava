use super::super::test_support::*;
use super::*;
#[test]
fn every_row_preserves_exact_original_path_identity_and_foreign_target_authority() {
    let modules = alternatives();
    let schedule = RowSchedule::new(&modules, 1024).unwrap();
    assert_eq!(schedule.instances().count(), 1);
    let instance = schedule.instances().next().unwrap();
    assert_eq!(
        schedule.row_names(instance).unwrap().collect::<Vec<_>>(),
        [Some("foreign"), Some("selected")]
    );
    let selected = schedule
        .originals(instance, Some("selected"), 1024)
        .unwrap();
    let foreign = schedule
        .originals(instance, Some("foreign"), 1024 + selected.metadata_bytes())
        .unwrap();
    assert_eq!(selected.row().instance(), foreign.row().instance());
    assert_ne!(selected.row().target(), foreign.row().target());
    let selected = &selected.sources()[0];
    let foreign = &foreign.sources()[0];
    assert_eq!(selected.node(), modules.discovery().nodes()[0].id());
    assert_eq!(selected.content().path(), "main.rava");
    assert_eq!(foreign.content().path(), "other.rava");
    assert_eq!(
        selected.captured().source().text(),
        foreign.captured().source().text()
    );
    assert_ne!(
        selected.captured().source().file(),
        foreign.captured().source().file()
    );
    assert!(std::ptr::eq(
        selected.captured(),
        modules.discovery().nodes()[0]
            .files()
            .iter()
            .find(|file| file.path().as_str() == "main.rava")
            .unwrap()
    ));
}
#[test]
fn fixed_package_has_one_unnamed_row_and_rejects_unknown_rows_and_instances() {
    let modules = materialize(
        vec![node(
            "app",
            &format!("{PROJECT}[modules]\nApp='main.rava'\n"),
            &[("main.rava", SOURCE)],
            &[],
        )],
        None,
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    assert_eq!(
        schedule.row_names(instance).unwrap().collect::<Vec<_>>(),
        [None]
    );
    assert_eq!(
        schedule
            .originals(instance, None, 0)
            .unwrap()
            .sources()
            .len(),
        1
    );
    let error = schedule
        .originals(instance, Some("missing"), 0)
        .err()
        .unwrap();
    validate(&error, &modules);
    let foreign = Digest::parse(&"0".repeat(64)).unwrap();
    validate(&schedule.row_names(&foreign).err().unwrap(), &modules);
    validate(
        &schedule.originals(&foreign, None, 0).err().unwrap(),
        &modules,
    );
}
#[test]
fn sixty_four_rows_keep_canonical_order_without_multiplying_sources() {
    let mut manifest = format!(
        "{PROJECT}[modules]\nApp='main.rava'\n[build]\nschema=1\nfeatures=['a','b','c','d','e','f']\n"
    );
    for row in (0..64).rev() {
        let features = ['a', 'b', 'c', 'd', 'e', 'f']
            .iter()
            .enumerate()
            .filter(|(bit, _)| row & (1 << bit) != 0)
            .map(|(_, name)| format!("'{name}'"))
            .collect::<Vec<_>>()
            .join(",");
        manifest.push_str(&format!("[[build.configurations]]\nname='r{row:02}'\ntarget='{}'\nfeatures=[{features}]\nprofile='development'\n", rava_stdlib::TARGET));
    }
    let modules = materialize(
        vec![node("app", &manifest, &[("main.rava", SOURCE)], &[])],
        Some("r00"),
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    let names = schedule.row_names(instance).unwrap().collect::<Vec<_>>();
    assert_eq!(names.len(), 64);
    for (index, name) in names.into_iter().enumerate() {
        assert_eq!(name, Some(format!("r{index:02}").as_str()));
        let row = schedule.originals(instance, name, 0).unwrap();
        assert_eq!(row.sources().len(), 1);
        assert_eq!(row.sources()[0].content().path(), "main.rava");
    }
}
#[test]
fn diamond_schedules_unique_instances_once_and_joins_each_physical_copy() {
    let app = format!(
        "{PROJECT}[modules]\nApp='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n"
    );
    let library = |domain: &str| {
        format!(
            "{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['{domain}']\n[modules]\n{domain}='main.rava'\n"
        )
    };
    let left = format!(
        "{}[dependencies.Leaf]\npath='../leaf/rava.toml'\n",
        library("Left")
    );
    let right = format!(
        "{}[dependencies.Leaf]\npath='../leaf/rava.toml'\n",
        library("Right")
    );
    let leaf = library("Leaf");
    let leaf_source = SOURCE.replace("App", "Leaf");
    let modules = materialize(
        vec![
            node(
                "app",
                &app,
                &[("main.rava", SOURCE)],
                &[("Left", 1), ("Right", 2)],
            ),
            node(
                "left",
                &left,
                &[("main.rava", &SOURCE.replace("App", "Left"))],
                &[("Leaf", 3)],
            ),
            node(
                "right",
                &right,
                &[("main.rava", &SOURCE.replace("App", "Right"))],
                &[("Leaf", 4)],
            ),
            node("leaf-a", &leaf, &[("main.rava", &leaf_source)], &[]),
            node("leaf-b", &leaf, &[("main.rava", &leaf_source)], &[]),
        ],
        None,
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let ordered = schedule.instances().collect::<Vec<_>>();
    assert_eq!(ordered.len(), 4);
    assert_eq!(ordered.last().unwrap(), &modules.instances().root());
    for (index, instance) in ordered.iter().enumerate() {
        for dependency in modules
            .instances()
            .instance(instance.as_str())
            .unwrap()
            .dependencies()
        {
            assert!(ordered[..index].contains(&&dependency.instance));
        }
    }
    let counts = ordered
        .iter()
        .map(|instance| schedule.row_names(instance).unwrap().count())
        .sum::<usize>();
    assert_eq!(counts, 4);
    let copies = modules.normalized().physical_nodes(ordered[0]).unwrap();
    assert_eq!(copies.len(), 2);
    let row = schedule.originals(ordered[0], None, 0).unwrap();
    assert_eq!(row.sources()[0].node(), copies[0]);
    assert_eq!(row.sources()[0].content().module().domain, "Leaf");
    assert_eq!(modules.discovery().nodes().len(), 5);
}
#[test]
fn shared_schedule_and_original_allowances_have_exact_peaks() {
    let modules = alternatives();
    let limit = crate::package::external::MAX_METADATA_BYTES;
    let initial = RowSchedule::new(&modules, 256).unwrap();
    let peak = initial.peak_metadata_bytes();
    drop(initial);
    let schedule = RowSchedule::new(&modules, limit - modules.metadata_bytes() - peak).unwrap();
    assert!(schedule.metadata_bytes() <= peak);
    let error = RowSchedule::new(&modules, limit - modules.metadata_bytes() - peak + 1)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    validate(&error, &modules);
    let instance = schedule.instances().next().unwrap();
    let row = schedule.originals(instance, Some("foreign"), 256).unwrap();
    let row_peak = row.peak_metadata_bytes();
    drop(row);
    let extra = limit - modules.metadata_bytes() - schedule.metadata_bytes() - row_peak;
    for _ in 0..3 {
        let row = schedule
            .originals(instance, Some("foreign"), extra)
            .unwrap();
        assert_eq!(row.metadata_bytes(), row_peak);
    }
    let error = schedule
        .originals(instance, Some("foreign"), extra + 1)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    validate(&error, &modules);
}
#[test]
fn captured_file_join_rejects_missing_path_digest_length_and_bytes() {
    let modules = alternatives();
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    let row = schedule.originals(instance, Some("foreign"), 0).unwrap();
    let original = row.sources()[0].captured();
    let manifest = snapshot(
        "/ordinary/rava.toml",
        &format!("{PROJECT}[modules]\nApp='other.rava'\n"),
    );
    let source = &manifest;
    // Test the bridge's exact file join with a separately owned malformed physical node.
    for mutation in 0..4 {
        let mut captured = CapturedLocalNode {
            id: modules.discovery().nodes()[0].id(),
            role: super::super::super::LocalRole::Application,
            manifest: super::super::super::captured_manifest::CapturedManifest::Ordinary(
                crate::package::manifest::Manifest::parse(source).unwrap(),
            ),
            manifest_source: source.clone(),
            files: vec![CapturedLocalFile {
                path: original.path().clone(),
                source: original.source().clone(),
                length: original.length(),
                digest: original.digest().clone(),
                physical: None,
            }],
            native: Vec::new(),
            input_digest: original.digest().clone(),
            physical: None,
        };
        match mutation {
            0 => captured.files.clear(),
            1 => captured.files[0].digest = Digest::parse(&"0".repeat(64)).unwrap(),
            2 => captured.files[0].length += 1,
            _ => captured.files[0].source = snapshot("/changed.rava", &SOURCE.replace("42", "43")),
        }
        assert!(exact_file(&captured, row.sources()[0].content()).is_err());
    }
}
