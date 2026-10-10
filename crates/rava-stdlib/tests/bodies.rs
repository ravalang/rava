//! Design 72 test 10 (Design 56 §4): the bundled String, Bytes and Text
//! modules hold no placeholder bodies. Every public function of a kernel calls
//! its own private intrinsic, and every ordinary definition calls something.
use serde_json::Value;

/// The body of `public def {name}(` in `source`: the lines after its
/// signature up to the next documentation block or the end.
fn body<'a>(source: &'a str, name: &str) -> Vec<&'a str> {
    let start = source
        .find(&format!("public def {name}("))
        .unwrap_or_else(|| panic!("no public def {name}"));
    let rest = &source[start..];
    let signature_end = rest.find(" =\n").unwrap() + 3;
    rest[signature_end..]
        .lines()
        .take_while(|line| !line.is_empty() && !line.starts_with("##"))
        .collect()
}

#[test]
fn bundled_text_modules_hold_no_placeholder_bodies() {
    let signatures: Value =
        serde_json::from_str(include_str!("../../../stdlib/bridge-signatures.json")).unwrap();
    for module in ["Rava.String", "Rava.Bytes", "Rava.Text"] {
        let path = format!("{}.rava", module.replace('.', "/"));
        let source = rava_stdlib::PAYLOAD_FILES
            .iter()
            .find(|file| file.path == path)
            .map(|file| std::str::from_utf8(file.bytes).unwrap())
            .unwrap();
        let row = signatures["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["module"] == module)
            .unwrap();
        let mut kernels = Vec::new();
        for operation in row["operations"].as_array().unwrap() {
            let name = operation["name"].as_str().unwrap();
            let intrinsic = operation["intrinsic"].as_str().unwrap();
            let body = body(source, name);
            assert_eq!(body.len(), 1, "{module}.{name}: {body:?}");
            assert!(
                body[0].starts_with(&format!("  return call {intrinsic}(")),
                "{module}.{name}: {body:?}"
            );
            kernels.push(name);
        }
        // The ordinary definitions: every other public function.
        for line in source.lines() {
            let Some(signature) = line.strip_prefix("public def ") else {
                continue;
            };
            let name = signature.split('(').next().unwrap();
            if kernels.contains(&name) {
                continue;
            }
            let body = body(source, name);
            assert!(
                body.iter().any(|line| line.contains("call ")),
                "{module}.{name} holds no call: {body:?}"
            );
        }
    }
}
