use super::*;
use serde_json::json;

#[test]
fn borrowed_test_matching_preserves_the_previous_exact_value_policy() {
    let modules = [
        ModuleIdentity::Project {
            domain: "Café 🌱".into(),
        },
        ModuleIdentity::Local {
            instance: "a".repeat(64),
            domain: "App".into(),
        },
        ModuleIdentity::Published {
            instance: "b".repeat(64),
            domain: "App".into(),
        },
        ModuleIdentity::Standalone {
            domain: Some("App".into()),
        },
        ModuleIdentity::Standalone { domain: None },
        ModuleIdentity::Core {
            catalog_digest: "c".repeat(64),
        },
        ModuleIdentity::Standard {
            bundle_digest: "d".repeat(64),
            domain: "Strings".into(),
        },
    ];
    let kinds = [
        SymbolKind::Function,
        SymbolKind::Record,
        SymbolKind::Variant,
        SymbolKind::Alias,
        SymbolKind::Noun,
        SymbolKind::Members,
        SymbolKind::Rule,
        SymbolKind::Constant,
        SymbolKind::Field,
        SymbolKind::Case,
        SymbolKind::Builtin,
    ];
    for module in modules {
        for kind in kinds {
            let symbol = SymbolRef {
                snapshot: "e".repeat(64),
                key: SymbolKey {
                    module: module.clone(),
                    kind,
                    name: vec!["quoted \" café".into(), "🌱".into()],
                },
            };
            for expected in [
                TestIdentity::Symbol(symbol.clone()),
                TestIdentity::Example(ExampleRef {
                    owner: symbol.clone(),
                    example: "example \" 🌱".into(),
                }),
            ] {
                let canonical = serde_json::to_value(&expected).unwrap();
                assert!(same_test(&canonical, &expected));
                let encoded = serde_json::to_string(&canonical)
                    .unwrap()
                    .replace('é', "\\u00e9");
                let escaped = serde_json::from_str::<Value>(&encoded).unwrap();
                assert!(same_test(&escaped, &expected));
                let mut mutations =
                    vec![json!(null), json!([]), json!("function"), canonical.clone()];
                mutations.last_mut().unwrap()["extra"] = true.into();
                let symbol_path = if matches!(expected, TestIdentity::Example(_)) {
                    Some("owner")
                } else {
                    None
                };
                for field in ["snapshot", "key", "name", "kind", "module"] {
                    let mut value = canonical.clone();
                    let selected = if let Some(path) = symbol_path {
                        &mut value[path]
                    } else {
                        &mut value
                    };
                    match field {
                        "snapshot" => selected["snapshot"] = "f".repeat(64).into(),
                        "key" => selected["key"]["extra"] = true.into(),
                        "name" => selected["key"]["name"].as_array_mut().unwrap().reverse(),
                        "kind" => selected["key"]["kind"] = json!({"function":null}),
                        "module" => selected["key"]["module"]["extra"] = true.into(),
                        _ => unreachable!(),
                    }
                    mutations.push(value);
                }
                let mut missing_domain = canonical.clone();
                let selected = if let Some(path) = symbol_path {
                    &mut missing_domain[path]
                } else {
                    &mut missing_domain
                };
                if selected["key"]["module"]
                    .as_object_mut()
                    .unwrap()
                    .remove("domain")
                    .is_some()
                {
                    mutations.push(missing_domain);
                }
                let mut changed_instance = canonical.clone();
                let selected = if let Some(path) = symbol_path {
                    &mut changed_instance[path]
                } else {
                    &mut changed_instance
                };
                if let Some(instance) = selected["key"]["module"].get_mut("instance") {
                    *instance = "f".repeat(64).into();
                    mutations.push(changed_instance);
                }
                if matches!(expected, TestIdentity::Example(_)) {
                    let mut value = canonical.clone();
                    value["example"] = "another example".into();
                    mutations.push(value);
                }
                for value in mutations {
                    assert_eq!(same_test(&value, &expected), value == canonical, "{value}");
                }
            }
        }
    }
}

// Measure actual vector capacity after the wire owner and workspace have dropped.
pub(crate) fn measured_metadata(value: &AdmittedTerminal) -> usize {
    size_of::<AdmittedTerminal>()
        + value.diagnostics.capacity() * size_of::<AdmittedDiagnostic>()
        + value
            .diagnostics
            .iter()
            .map(|item| item.metadata_bytes() - size_of::<AdmittedDiagnostic>())
            .sum::<usize>()
}
