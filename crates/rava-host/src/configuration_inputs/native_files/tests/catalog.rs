//! Re-sign the fixture's finite object graph after an intentional inventory change.
use super::*;
use rava_source::configuration::{ApprovedCatalogRow, MAX_CATALOG_BYTES, MAX_INVENTORY_BYTES};
use serde_json::{Value, json};

fn replace(value: &mut Value, before: &str, after: &str) {
    match value {
        Value::String(s) if s == before => *s = after.to_owned(),
        Value::Array(rows) => rows.iter_mut().for_each(|v| replace(v, before, after)),
        Value::Object(rows) => rows.values_mut().for_each(|v| replace(v, before, after)),
        _ => {}
    }
}
fn encode(value: &Value) -> Vec<u8> {
    rava_source::canonical::encode(value, MAX_INVENTORY_BYTES).unwrap()
}

pub(in crate::configuration_inputs) fn rewrite(
    fixture: &mut Fixture,
    mut change: impl FnMut(&mut Value),
) {
    let mut objects: Vec<_> = fixture.catalog["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let digest = row["digest"].as_str().unwrap().to_owned();
            let bytes = fs::read(fixture.root.join("objects").join(&digest)).unwrap();
            let mut value = serde_json::from_slice::<Value>(&bytes).ok();
            if let Some(value) = &mut value {
                change(value);
            }
            (digest, row["kind"].clone(), bytes, value)
        })
        .collect();
    let mut settled = false;
    for _ in 0..64 {
        for row in fixture.catalog["rows"].as_array().unwrap() {
            let object = objects
                .iter_mut()
                .find(|o| o.0 == row["qualification"].as_str().unwrap())
                .unwrap();
            object.3.as_mut().unwrap()["toolchain_digest"] =
                crate::hash(&encode(&row["toolchain"])).into();
        }
        let mut changed = false;
        for i in 0..objects.len() {
            let Some(value) = &objects[i].3 else { continue };
            let bytes = encode(value);
            let digest = crate::hash(&bytes);
            if digest == objects[i].0 {
                continue;
            }
            changed = true;
            let old = std::mem::replace(&mut objects[i].0, digest.clone());
            objects[i].2 = bytes;
            replace(&mut fixture.catalog, &old, &digest);
            for object in &mut objects {
                if let Some(value) = &mut object.3 {
                    replace(value, &old, &digest);
                }
            }
        }
        if !changed {
            settled = true;
            break;
        }
    }
    assert!(settled);
    objects.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    fixture.catalog["objects"] = objects
        .iter()
        .map(|o| json!({"digest":o.0,"kind":o.1,"length":o.2.len()}))
        .collect();
    let bytes = encode(&fixture.catalog);
    fs::write(fixture.root.join("catalog.json"), &bytes).unwrap();
    fixture.locations = ObjectLocations::from_rows(
        objects
            .iter()
            .map(|o| {
                let path = fixture.root.join("objects").join(&o.0);
                fs::write(&path, &o.2).unwrap();
                ObjectLocation {
                    digest: Digest::parse(&o.0).unwrap(),
                    path,
                }
            })
            .collect(),
    );
    fixture.selected = HostCatalogSelection::new(
        Digest::parse(&crate::hash(&bytes)).unwrap(),
        fixture.catalog["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| ApprovedCatalogRow {
                target: row["target"].as_str().unwrap().into(),
                profile: if row["profile"] == "development" {
                    BuildProfile::Development
                } else {
                    BuildProfile::Release
                },
                qualification: Digest::parse(row["qualification"].as_str().unwrap()).unwrap(),
            })
            .collect(),
        MAX_CATALOG_BYTES,
    )
    .unwrap();
}
