use super::*;
use serde_json::{Value as Json, json};

fn selection(name: &str, features: &[&str]) -> Arc<CheckedConfiguration> {
    Arc::new(
        configuration_fixture::catalog(crate::package::hash)
            .select(
                ConfigurationSelection {
                    root_configuration: Some(name),
                    root_features: features,
                    target: rava_stdlib::TARGET,
                    profile: BuildProfile::Development,
                },
                METADATA,
            )
            .unwrap(),
    )
}

fn fixture() -> Fixture {
    let mut f = Fixture::new(false);
    f.configuration = selection("standard", &[]);
    let mut manifest = fs::read_to_string(f.manifest()).unwrap();
    manifest.push_str(&format!(
        "[build]\nschema=1\nfeatures=['compact']\n[[build.configurations]]\nname='standard'\ntarget='{}'\nfeatures=[]\nprofile='development'\n[[build.configurations]]\nname='compact'\ntarget='{}'\nfeatures=['compact']\nprofile='development'\n[build.modules.App]\nalternatives=[{{configuration='standard',path='main.rava'}},{{configuration='compact',path='compact.rava'}}]\n",
        rava_stdlib::TARGET,
        rava_stdlib::TARGET,
    ));
    fs::write(f.manifest(), manifest).unwrap();
    fs::write(
        f.root.join("app/compact.rava"),
        "domain App\n# café 🌱\ndef main() ret Int =\n  return 43\n",
    )
    .unwrap();
    f
}

#[test]
fn named_build_row_updates_loads_and_replays_the_complete_original_family() {
    let f = fixture();
    let error = reject(f.load(0));
    assert_eq!(error.diagnostics[0].code, "E_LOCK_MISSING");
    assert!(!f.lock().exists());
    let package = f.update().unwrap();
    assert_eq!(run(&package), "42\n");
    assert!(Arc::ptr_eq(
        package.configuration().unwrap(),
        &f.configuration
    ));
    assert_eq!(
        package
            .resolved_sources()
            .unwrap()
            .content()
            .checked_row_count(),
        Some(2)
    );
    let bytes = fs::read(f.lock()).unwrap();
    let record: Json = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        record["configuration_digest"],
        json!(f.configuration.digest().as_str())
    );
    assert_eq!(
        record["interface_evidence"][0]["checked_contexts"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let loaded = f.load(8_192).unwrap();
    assert_eq!(run(&loaded), "42\n");
    assert_eq!(fs::read(f.lock()).unwrap(), bytes);
    let store = f.store();
    fs::remove_file(f.source()).unwrap();
    fs::remove_file(f.root.join("app/compact.rava")).unwrap();
    fs::remove_file(f.manifest()).unwrap();
    let replay = super::super::super::validation::validate(
        &loaded,
        &bytes,
        &store,
        loaded.metadata_bytes() + bytes.len(),
        |_, _| panic!("same admitted named row"),
    )
    .unwrap();
    assert_eq!(replay.checked().bytes(), bytes);
    assert_eq!(run(&loaded), "42\n");
}

#[test]
fn explicit_row_change_restores_the_previous_named_selection_and_preserves_stale_lock_bytes() {
    let f = fixture();
    f.update().unwrap();
    let before = fs::read(f.lock()).unwrap();
    let standard = f.configuration.clone();
    let compact = selection("compact", &["compact"]);
    let path = f.manifest();
    let context = f.context();
    let store = f.store();
    reject(Package::load_configured(
        &path,
        compact.clone(),
        &context,
        &store,
        0,
        |_, _| panic!("different selection is refused before restoration"),
    ));
    assert_eq!(fs::read(f.lock()).unwrap(), before);
    let mut calls = 0;
    let updated = Package::update_configured_lock(
        &path,
        compact.clone(),
        &context,
        &store,
        0,
        |key, remaining| {
            calls += 1;
            assert_eq!(key, standard.digest().as_str());
            assert!(remaining < METADATA);
            Ok(standard.clone())
        },
    )
    .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(run(&updated), "43\n");
    assert!(Arc::ptr_eq(updated.configuration().unwrap(), &compact));
    let current = fs::read(f.lock()).unwrap();
    assert_ne!(current, before);
    let loaded = Package::load_configured(&path, compact, &context, &store, 0, |key, _| {
        assert_eq!(key, standard.digest().as_str());
        Ok(standard.clone())
    })
    .unwrap();
    assert_eq!(run(&loaded), "43\n");
    fs::write(
        f.source(),
        "domain App\ndef main() ret Int =\n  return true\n",
    )
    .unwrap();
    let mut restored_selections = Vec::new();
    let error = reject(Package::update_configured_lock(
        &path,
        standard.clone(),
        &context,
        &store,
        0,
        |key, _| {
            restored_selections.push(key.to_owned());
            if key == loaded.configuration().unwrap().digest().as_str() {
                Ok(loaded.configuration().unwrap().clone())
            } else {
                assert_eq!(key, standard.digest().as_str());
                Ok(standard.clone())
            }
        },
    ));
    assert_eq!(
        restored_selections,
        [
            loaded.configuration().unwrap().digest().as_str(),
            standard.digest().as_str(),
        ]
    );
    assert!(!error.diagnostics.is_empty());
    assert_eq!(fs::read(f.lock()).unwrap(), current);
}
