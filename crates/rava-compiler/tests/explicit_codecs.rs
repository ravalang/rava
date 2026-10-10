//! Imported Design60 application witnesses and nominal/private boundaries.
mod support;
use rava_compiler::{package::Package, standard::StandardContext};
use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const OWNER: &str = include_str!("codec_fixtures/private-owner.rava");
const CASES: &[(&str, &str)] = &[
    (
        "composition",
        include_str!("codec_fixtures/composition.rava"),
    ),
    (
        "configuration-row",
        include_str!("codec_fixtures/configuration-row.rava"),
    ),
    (
        "field-order",
        include_str!("codec_fixtures/field-order.rava"),
    ),
    (
        "json-baseline",
        include_str!("codec_fixtures/json-baseline.rava"),
    ),
    (
        "json-values",
        include_str!("codec_fixtures/json-values.rava"),
    ),
    ("legacy", include_str!("codec_fixtures/legacy.rava")),
    ("presence", include_str!("codec_fixtures/presence.rava")),
    (
        "text-float-policy",
        include_str!("codec_fixtures/text-float-policy.rava"),
    ),
    ("variants", include_str!("codec_fixtures/variants.rava")),
];
struct Fixture {
    root: PathBuf,
    context: StandardContext,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-codec-imports-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let bundle = root.join("bundle");
        rava_stdlib::write_payload(&bundle).unwrap();
        Self {
            root,
            context: StandardContext::from_root(bundle),
        }
    }
    fn load(&self, name: &str, source: &str) -> Package {
        let root = self.root.join(name);
        fs::create_dir(&root).unwrap();
        fs::write(root.join("app.rava"), source).unwrap();
        fs::write(root.join("owner.rava"), OWNER).unwrap();
        let domain = source
            .lines()
            .find_map(|line| line.strip_prefix("domain "))
            .unwrap();
        fs::write(root.join("rava.toml"), format!("[project]\nname='codec-test'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[standard]\nmodules=['Rava.Codec','Rava.Failure','Rava.Json']\n[modules]\n'{domain}'='app.rava'\nOwner='owner.rava'\n")).unwrap();
        Package::load_with_context(&root.join("rava.toml"), &self.context).unwrap()
    }
    fn execute(&self, name: &str, source: &str) {
        let package = self.load(name, source);
        let program = package
            .compile(None)
            .unwrap_or_else(|errors| panic!("{name}: {errors:#?}"));
        assert_eq!(
            rava_reference::execute(&program, Default::default())
                .unwrap_or_else(|error| panic!("{name}: {error:#?}"))
                .output,
            "true\n",
            "{name}"
        );
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn imported_application_profiles_preserve_composition_presence_and_exact_values() {
    let fixture = Fixture::new();
    for &(name, source) in CASES {
        fixture.execute(name, source);
    }
}

#[test]
fn every_codec_and_json_operation_example_executes_from_the_installed_payload() {
    let fixture = Fixture::new();
    let mut examples = Vec::new();
    for module in [
        include_str!("../../../stdlib/Rava/Codec.rava"),
        include_str!("../../../stdlib/Rava/Json.rava"),
    ] {
        let mut name = None;
        let mut body = None;
        for line in module.lines() {
            if let Some(example) = line.strip_prefix("## @example ") {
                assert!(example.ends_with(" test"));
                name = Some(example.trim_end_matches(" test").to_string());
            } else if line == "## ```rava" && name.is_some() {
                body = Some(String::new());
            } else if line == "## ```" && body.is_some() {
                examples.push((name.take().unwrap(), body.take().unwrap()));
            } else if let Some(body) = body.as_mut() {
                body.push_str(line.strip_prefix("## ").unwrap_or(""));
                body.push('\n');
            }
        }
    }
    assert_eq!(examples.len(), 17);
    for (name, source) in examples {
        fixture.execute(&format!("example-{name}"), &source);
    }
}

#[test]
fn private_carriers_callbacks_and_affine_results_keep_their_boundaries() {
    let fixture = Fixture::new();
    let cases = [
        (
            "json",
            "domain Application\ndef main() ret Json =\n  return Json {root: DataNode.NullNode}\n",
            "E_TYPE",
        ),
        (
            "finite",
            "domain Application\ndef main() ret FiniteDecimal =\n  return FiniteDecimal {value: 1.0}\n",
            "E_TYPE",
        ),
        (
            "certificate",
            "domain Application\ndef main() ret ValidatedTree =\n  return ValidatedTree {value: DataTree {root: DataNode.NullNode}, schema_name: \"made up\", schema_version: \"1\"}\n",
            "E_TYPE",
        ),
        (
            "private-choice",
            "domain Application\nimport Owner as Owner\ndef main() ret Bool =\n  let secret be Owner.Choice.Nothing\n  return true\n",
            "E_PRIVATE",
        ),
        (
            "private-record",
            "domain Application\nimport Owner as Owner\ndef main() ret Bool =\n  let secret be Owner.SecretRecord {choice: Owner.Choice.Nothing}\n  return true\n",
            "E_PRIVATE",
        ),
        (
            "different-reason-composition",
            "domain Application\nimport Rava.Codec as Codecs\ndef left decode(from value of Int) ret Outcome of Int because String =\n  return perfect with value\ndef left encode(value of Int) ret Outcome of Int because String =\n  return perfect with value\ndef right decode(from value of Int) ret Outcome of Int because Bool =\n  return perfect with value\ndef right encode(value of Int) ret Outcome of Int because Bool =\n  return perfect with value\ndef main() ret Bool =\n  let first be Codecs.ValueCodec {decode: function left decode, encode: function left encode}\n  let second be Codecs.ValueCodec {decode: function right decode, encode: function right encode}\n  let composed be call Codecs.compose codecs(first: first, second: second)\n  return true\n",
            "E_TYPE",
        ),
        (
            "effectful-callback",
            "domain Application\nimport Rava.Codec as Codecs\ndef read value(from value of Int) ret Outcome of Int because String requires [Clock] =\n  return perfect with value\ndef write value(value of Int) ret Outcome of Int because String =\n  return perfect with value\ndef main() ret Bool =\n  let codec be Codecs.ValueCodec {decode: function read value, encode: function write value}\n  return true\n",
            "E_EFFECT",
        ),
        (
            "affine-validation",
            "domain Application\nimport Rava.Codec as Codecs\ntype Issue is either\n  Rejected\ndef discard(using codec of Codecs.ValueCodec of (DataNode, Stream of (Bytes, StreamIssue), Issue)) ret Outcome of Unit because Issue =\n  return call Codecs.validate representation(value: DataNode.NullNode, using: codec)\ndef main() ret Bool =\n  return true\n",
            "E_RESOURCE",
        ),
    ];
    for (name, source, code) in cases {
        let errors = fixture.load(name, source).compile(None).unwrap_err();
        assert!(errors.iter().any(|d| d.code == code), "{name}: {errors:#?}");
    }
}

#[test]
fn core_rechecks_standard_owner_bundle_and_failure_generic_arguments() {
    fn update_form(form: &mut InlineType, original: &SymbolKey, mode: usize) {
        match form {
            InlineType::Named {
                declaration,
                arguments,
                ..
            } => {
                if declaration == original {
                    match mode {
                        0 => {
                            declaration.module = ModuleIdentity::Project {
                                domain: "Rava.Codec".into(),
                            };
                        }
                        1 => {
                            declaration.module = ModuleIdentity::Standard {
                                bundle_digest: "0".repeat(64),
                                domain: "Rava.Codec".into(),
                            };
                        }
                        _ => arguments.swap(0, 1),
                    }
                }
                for argument in arguments {
                    update_form(argument, original, mode);
                }
            }
            InlineType::Function {
                parameters, result, ..
            } => {
                for parameter in parameters {
                    update_form(&mut parameter.ty, original, mode);
                }
                update_form(result, original, mode);
            }
            InlineType::Validated { value, .. } => update_form(value, original, mode),
            InlineType::Parameter { .. } | InlineType::Opaque { .. } => (),
        }
    }
    let fixture = Fixture::new();
    let package = fixture.load("identity", "domain Application\nimport Rava.Codec as Codecs\ndef main() ret Outcome of Unit because Codecs.FieldFailure =\n  let maximum be when call as natural(value: 1)\n    is perfect with value then\n      yield value\n    is imperfect with _ then\n      return perfect with ()\n  return call Codecs.check tree limits(value: DataTree {root: DataNode.NullNode}, within: Codecs.TreeLimits {maximum_nodes: maximum, maximum_depth: maximum, maximum_string_bytes: maximum, maximum_number_bits: maximum})\n");
    let program = package.compile(None).unwrap();
    support::reverify(
        &program,
        program.functions().to_vec(),
        program.records().to_vec(),
        program.variants().to_vec(),
        program.metadata().to_vec(),
    )
    .unwrap();
    for mode in 0..3 {
        let mut metadata = program.metadata().to_vec();
        let wanted = if mode == 2 { "Failure" } else { "TreeLimits" };
        let nominal = metadata
            .iter_mut()
            .filter_map(|m| m.nominal.as_mut())
            .find(|n| n.declaration.name == [wanted])
            .unwrap();
        let original = nominal.declaration.clone();
        match mode {
            0 => {
                nominal.declaration.module = ModuleIdentity::Project {
                    domain: "Rava.Codec".into(),
                }
            }
            1 => {
                nominal.declaration.module = ModuleIdentity::Standard {
                    bundle_digest: "0".repeat(64),
                    domain: "Rava.Codec".into(),
                }
            }
            _ => nominal.arguments.swap(0, 1),
        }
        // Keep all checked inline occurrences coherent with the forged nominal
        // identity. The intrinsic validator must reject the claimed owner,
        // bundle or generic arguments after ordinary form consistency succeeds.
        for form in metadata.iter_mut().filter_map(|m| m.form.as_mut()) {
            update_form(form, &original, mode);
        }
        let error = support::reverify(
            &program,
            program.functions().to_vec(),
            program.records().to_vec(),
            program.variants().to_vec(),
            metadata,
        )
        .unwrap_err();
        assert_eq!(
            error.1.check,
            if mode < 2 {
                rava_core::verification::Check::ConceptSourceTypeMissing
            } else {
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch
            },
            "mode {mode}: {error:#?}"
        );
    }
}
