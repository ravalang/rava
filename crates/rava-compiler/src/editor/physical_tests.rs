use super::*;
use crate::{
    package::{Package, external::Digest, local},
    standard::StandardContext,
};
use rava_source::{SourceLimit, SourceStore};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-editor-physical-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn put(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const PROJECT: &str = "[project]\nname='editor-copy'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
const LIBRARY: &str = "# café 🌱\r\ndomain Library\r\npublic def choose(first item of Int, second other of Int) ret Int =\r\n  return item\r\npublic def inspect(count of Int, words of String) ret Int =\r\n  return call choose(first: count, second: count)\r\n";

#[test]
fn equivalent_call_queries_keep_the_original_candidate_spans_and_reject_foreign_snapshots() {
    let fixture = Fixture::new();
    fixture.put("app/rava.toml", &format!("{PROJECT}[modules]\nApp='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n"));
    fixture.put("app/main.rava", "domain App\nimport Left.Library as Left\nimport Right.Library as Right\ndef main() ret Int =\n  return 0\n");
    for name in ["left", "right"] {
        fixture.put(&format!("{name}/rava.toml"), &format!("{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='main.rava'\n"));
        fixture.put(&format!("{name}/main.rava"), LIBRARY);
    }
    let discovery = Arc::new(local::capture(&fixture.0.join("app/rava.toml")).unwrap());
    let identities = local::identify_local(
        &discovery,
        &local::LocalIdentityContext::new(
            rava_stdlib::LANGUAGE_PROFILE,
            Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    let package = Package::from_local_capture(
        discovery,
        identities,
        &StandardContext::from_root("/absent-editor-standard"),
    )
    .unwrap();
    let graph = package.resolved_sources().unwrap();
    let left = graph
        .sources()
        .iter()
        .find(|s| s.snapshot().name().ends_with("/left/main.rava"))
        .unwrap()
        .snapshot();
    let right = graph
        .sources()
        .iter()
        .find(|s| s.snapshot().name().ends_with("/right/main.rava"))
        .unwrap()
        .snapshot();
    let context = ReceiverContext::from_package(&package).unwrap();
    let callee_at = LIBRARY.find("call choose").unwrap() + 5;
    let cursor_at = LIBRARY.find("second: count").unwrap() + 8;
    // First left call fills the canonical result cache. Right then reuses its
    // checked meaning while retaining the right-hand original in all positions.
    for source in [left, right, left, right] {
        let module = ast::parse(source).unwrap();
        let candidates = [
            module.functions[1].parameters[0].name_span,
            module.functions[1].parameters[1].name_span,
        ];
        let result = context
            .call_assistance(
                source.span(callee_at..callee_at + 6).unwrap(),
                source.span(cursor_at..cursor_at).unwrap(),
                Some("second"),
                &candidates,
            )
            .unwrap();
        assert_eq!(result.expected.as_deref(), Some("Int"));
        assert_eq!(
            result.candidates,
            [
                (candidates[0], Compatibility::Compatible),
                (candidates[1], Compatibility::Incompatible)
            ]
        );
        assert!(
            result
                .candidates
                .iter()
                .all(|(span, _)| span.file() == source.file()
                    && span.revision() == source.revision())
        );
    }
    assert!(
        context
            .call_assistance(
                left.span(callee_at..callee_at + 6).unwrap(),
                right.span(cursor_at..cursor_at).unwrap(),
                Some("second"),
                &[]
            )
            .is_none()
    );
    let foreign = SourceStore::default()
        .add(right.name(), LIBRARY.as_bytes(), SourceLimit::default())
        .unwrap();
    assert!(
        context
            .call_assistance(
                foreign.span(callee_at..callee_at + 6).unwrap(),
                foreign.span(cursor_at..cursor_at).unwrap(),
                Some("second"),
                &[]
            )
            .is_none()
    );
    let original = ast::parse(right).unwrap().functions[1].parameters[0].name_span;
    assert!(
        context
            .call_assistance(
                right.span(callee_at..callee_at + 6).unwrap(),
                right.span(cursor_at..cursor_at).unwrap(),
                Some("second"),
                &vec![original; 257]
            )
            .is_none()
    );
}
