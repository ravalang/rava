use super::super::tests::Fixture;
use super::*;
use rava_source::configuration::CatalogAllowance;
use serde_json::{Value as Json, json};

fn record(fixture: &Fixture) -> Json {
    let objects = fixture.catalog["objects"].as_array().unwrap();
    json!({
        "schema":"rava.local-catalog-bindings", "version":1,
        "catalog":fixture.selected.catalog_digest().as_str(),
        "objects":fixture.locations.rows().iter().map(|row| json!({"digest":row.digest.as_str(),"file":row.path})).collect::<Vec<_>>(),
        "inventories":objects.iter().filter(|row| matches!(row["kind"].as_str(),Some("artifact"|"native-tool"|"tool-data")))
            .map(|row|json!({"inventory":row["digest"],"root":"/unavailable-native-inputs"})).collect::<Vec<_>>(),
        "reports":["/retained/qualification.json"]
    })
}
fn encode(record: &Json) -> Vec<u8> {
    rava_source::canonical::encode(record, 4 * MAX_BYTES).unwrap()
}
fn read(record: &Json, fixture: &Fixture) -> Result<LocalBindings, LoadError> {
    LocalBindings::read(
        &encode(record),
        fixture.selected.catalog_digest(),
        MAX_CONFIGURATION_BYTES,
    )
}

#[test]
fn published_shape_joins_the_catalog_without_opening_native_roots() {
    let fixture = Fixture::new();
    let bindings = read(&record(&fixture), &fixture).unwrap();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    bindings.validate_catalog(&catalog).unwrap();
    assert_eq!(
        bindings.object_locations().rows().len(),
        catalog.record().objects.len()
    );
    assert!(
        !bindings
            .native_locations(&catalog)
            .unwrap()
            .rows()
            .is_empty()
    );
    assert!(
        bindings
            .native_locations(&catalog)
            .unwrap()
            .rows()
            .iter()
            .all(|row| row.root == Path::new("/unavailable-native-inputs"))
    );
    assert_eq!(
        bindings.reports(),
        [PathBuf::from("/retained/qualification.json")]
    );
}

#[test]
fn missing_extra_duplicate_and_nonphysical_inventory_bindings_reject() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let original = record(&fixture);
    for key in ["objects", "inventories"] {
        let mut missing = original.clone();
        missing[key].as_array_mut().unwrap().pop();
        assert!(
            read(&missing, &fixture)
                .unwrap()
                .validate_catalog(&catalog)
                .is_err()
        );
        let mut duplicate = original.clone();
        let first = duplicate[key][0].clone();
        duplicate[key].as_array_mut().unwrap().insert(0, first);
        assert!(read(&duplicate, &fixture).is_err());
    }
    let nonphysical = catalog
        .record()
        .objects
        .iter()
        .find(|object| {
            !matches!(
                object.kind,
                ObjectKind::Artifact | ObjectKind::NativeTool | ObjectKind::ToolData
            )
        })
        .unwrap();
    let mut extra = original.clone();
    let values = extra["inventories"].as_array_mut().unwrap();
    values.push(json!({"inventory":nonphysical.digest.as_str(), "root":"/extra"}));
    values.sort_by(|a, b| a["inventory"].as_str().cmp(&b["inventory"].as_str()));
    assert!(
        read(&extra, &fixture)
            .unwrap()
            .native_locations(&catalog)
            .is_err()
    );
    let mut wrong_object = original.clone();
    wrong_object["objects"][0]["digest"] = json!("0".repeat(64));
    assert!(
        read(&wrong_object, &fixture)
            .unwrap()
            .validate_catalog(&catalog)
            .is_err()
    );
}

#[test]
fn catalog_selection_and_closed_canonical_schema_are_required() {
    let fixture = Fixture::new();
    let original = record(&fixture);
    let other = Digest::parse(&"f".repeat(64)).unwrap();
    assert!(LocalBindings::read(&encode(&original), &other, MAX_CONFIGURATION_BYTES).is_err());
    let mut forged = original.clone();
    forged["catalog"] = json!(other.as_str());
    let forged = LocalBindings::read(&encode(&forged), &other, MAX_CONFIGURATION_BYTES).unwrap();
    assert!(
        forged
            .validate_catalog(&fixture.load(CatalogAllowance::default()).unwrap())
            .is_err()
    );
    for (field, value) in [
        ("schema", json!("other")),
        ("version", json!(2)),
        ("extra", json!(false)),
        ("reports", json!([])),
    ] {
        let mut changed = original.clone();
        changed[field] = value;
        assert!(read(&changed, &fixture).is_err(), "{field}");
    }
    let canonical = String::from_utf8(encode(&original)).unwrap();
    let duplicate = canonical.replacen(
        "{",
        &format!("{{\"catalog\":\"{}\",", fixture.selected.catalog_digest()),
        1,
    );
    assert!(
        LocalBindings::read(
            duplicate.as_bytes(),
            fixture.selected.catalog_digest(),
            MAX_CONFIGURATION_BYTES
        )
        .is_err()
    );
    assert!(
        LocalBindings::read(
            canonical.trim_end().as_bytes(),
            fixture.selected.catalog_digest(),
            MAX_CONFIGURATION_BYTES
        )
        .is_err()
    );
}

#[test]
fn unicode_escaped_paths_and_producer_root_spelling_are_preserved() {
    let fixture = Fixture::new();
    let mut value = record(&fixture);
    value["reports"] = json!(["/", "/résultats/line\n\"file\".json", "/😀/report.json"]);
    value["inventories"][0]["root"] = json!("/");
    let bindings = read(&value, &fixture).unwrap();
    assert_eq!(
        bindings.reports()[1],
        PathBuf::from("/résultats/line\n\"file\".json")
    );
    assert_eq!(bindings.native.rows()[0].root, Path::new("/"));
    for invalid in [
        "",
        "relative",
        "/trailing/",
        "/a//b",
        "/./file",
        "/a/../file",
        "/nul\0file",
        "/back\\slash",
    ] {
        let mut changed = value.clone();
        changed["reports"] = json!([invalid]);
        assert!(read(&changed, &fixture).is_err(), "{invalid:?}");
    }
    let mut too_deep = value.clone();
    too_deep["reports"] = json!([format!("/{}", vec!["a"; 129].join("/"))]);
    assert!(read(&too_deep, &fixture).is_err());
    value["reports"] = json!([format!("/{}", vec!["a"; 128].join("/"))]);
    assert!(read(&value, &fixture).is_ok());
    value["objects"][0]["file"] = json!("/");
    assert!(read(&value, &fixture).is_err());
}

#[test]
fn document_path_and_collection_limits_reject_before_owned_growth() {
    let fixture = Fixture::new();
    let original = record(&fixture);
    let mut large = original.clone();
    large["reports"] = json!([format!("/{}", "😀".repeat(MAX_PATH / 4 + 1))]);
    assert!(matches!(
        read(&large, &fixture),
        Err(LoadError::Configuration(_))
    ));
    let mut reports = original.clone();
    reports["reports"] = json!(
        (0..=MAX_REPORTS)
            .map(|i| format!("/report-{i:04}"))
            .collect::<Vec<_>>()
    );
    assert!(matches!(
        read(&reports, &fixture),
        Err(LoadError::Configuration(_))
    ));
    for key in ["objects", "inventories"] {
        let mut too_many = original.clone();
        too_many[key] = Json::Array(vec![original[key][0].clone(); MAX_OBJECTS + 1]);
        assert!(read(&too_many, &fixture).is_err());
    }
    assert!(matches!(
        LocalBindings::read(
            &vec![b' '; MAX_BYTES + 1],
            fixture.selected.catalog_digest(),
            MAX_CONFIGURATION_BYTES
        ),
        Err(LoadError::Configuration(_))
    ));
}

#[test]
fn exact_peak_admission_releases_the_parser_index_and_retains_every_capacity() {
    let fixture = Fixture::new();
    let bytes = encode(&record(&fixture));
    let measured = LocalBindings::read(
        &bytes,
        fixture.selected.catalog_digest(),
        MAX_CONFIGURATION_BYTES,
    )
    .unwrap();
    let retained = size_of::<LocalBindings>()
        + measured.catalog.storage_bytes()
        + measured.objects.0.capacity() * size_of::<ObjectLocation>()
        + measured
            .objects
            .rows()
            .iter()
            .map(|row| row.digest.storage_bytes() + row.path.capacity())
            .sum::<usize>()
        + measured.native.metadata_bytes()
        - size_of::<NativeLocations>()
        + measured.reports.capacity() * size_of::<PathBuf>()
        + measured
            .reports
            .iter()
            .map(|path| path.capacity())
            .sum::<usize>();
    assert_eq!(measured.metadata_bytes(), retained);
    assert!(measured.peak_metadata_bytes() > retained);
    let exact = LocalBindings::read(
        &bytes,
        fixture.selected.catalog_digest(),
        measured.peak_metadata_bytes(),
    )
    .unwrap();
    assert_eq!(exact.metadata_bytes(), retained);
    assert!(matches!(
        LocalBindings::read(
            &bytes,
            fixture.selected.catalog_digest(),
            measured.peak_metadata_bytes() - 1
        ),
        Err(LoadError::Configuration(_))
    ));
}
