//! Original source declarations collected before linking or synthetic lowering.
use rava_core::source_ownership::{SourceDeclaration, SourceOwnership, SourceOwnershipTable};
use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind};
use rava_source::{Diagnostic, SourceSnapshot, Span};
use rava_syntax as ast;
use std::sync::Arc;

mod resolved;
#[cfg(test)]
pub(crate) use resolved::check_selected;
pub(crate) use resolved::{check_resolved, check_resolved_with_example, retained_bytes};

/// All source ranges refer to the loader's immutable snapshot. The table checks
/// their ownership and admission limits before consumers can obtain declarations.
pub(crate) fn collect(
    snapshot: Arc<SourceSnapshot>,
    module: &ast::Module,
    identity: ModuleIdentity,
) -> SourceOwnership {
    collect_into(snapshot, module, identity, Vec::new())
}

fn collect_into(
    snapshot: Arc<SourceSnapshot>,
    module: &ast::Module,
    identity: ModuleIdentity,
    mut declarations: Vec<SourceDeclaration>,
) -> SourceOwnership {
    let mut add = |kind: SymbolKind, name: Vec<String>, declaration_span: Span| {
        declarations.push(SourceDeclaration {
            key: SymbolKey {
                module: identity.clone(),
                kind,
                name,
            },
            kind,
            declaration_span,
        });
    };
    for declaration in &module.functions {
        add(
            SymbolKind::Function,
            vec![declaration.name.clone()],
            declaration.span,
        );
    }
    for declaration in &module.records {
        add(
            SymbolKind::Record,
            vec![declaration.name.clone()],
            declaration.span,
        );
        for field in &declaration.fields {
            add(
                SymbolKind::Field,
                vec![declaration.name.clone(), field.name.clone()],
                source_row(module, field.private_span.unwrap_or(field.span)),
            );
        }
    }
    for declaration in &module.variants {
        add(
            SymbolKind::Variant,
            vec![declaration.name.clone()],
            declaration.span,
        );
        for case in &declaration.cases {
            add(
                SymbolKind::Case,
                vec![declaration.name.clone(), case.name.clone()],
                source_row(module, case.span),
            );
        }
    }
    for declaration in &module.aliases {
        // Alias AST retains the name/type rather than a whole-declaration span.
        // The logical source row includes the original alias keyword and target.
        let start = keyword_before(module, declaration.name_span, "alias");
        add(
            SymbolKind::Alias,
            vec![declaration.name.clone()],
            source_row(module, start),
        );
    }
    for declaration in &module.rules {
        add(
            SymbolKind::Rule,
            vec![declaration.name.clone()],
            declaration.span,
        );
    }
    for declaration in &module.nouns {
        add(
            SymbolKind::Noun,
            vec![declaration.name.clone()],
            declaration.span,
        );
    }
    for declaration in &module.members {
        add(
            SymbolKind::Members,
            vec![declaration.name.clone()],
            declaration.span,
        );
    }
    for declaration in &module.constants {
        if let ast::Statement::Let {
            name, span, value, ..
        } = declaration
        {
            let start = keyword_before(module, *span, "let");
            add(
                SymbolKind::Constant,
                vec![name.clone()],
                start.join(value.span).unwrap_or(start),
            );
        }
    }
    SourceOwnership {
        content_digest: crate::package::hash(snapshot.text().as_bytes()),
        snapshot,
        module: identity,
        declarations,
    }
}

/// Admit all owned source-key copies before constructing the collection. The
/// selected legacy standalone mapping is measured before its domain is copied.
pub(crate) fn collect_with_budget(
    snapshot: Arc<SourceSnapshot>,
    module: &ast::Module,
    identity: &ModuleIdentity,
    project_domain: Option<&str>,
    budget: &mut crate::package::interface::admission::Budget,
) -> Result<SourceOwnership, Diagnostic> {
    let (count, bytes) = collection_storage(module, identity, project_domain);
    budget.reserve(bytes)?;
    let declarations = budget.vector(count)?;
    let identity = match project_domain {
        Some(domain) => ModuleIdentity::Project {
            domain: domain.into(),
        },
        None => identity.clone(),
    };
    Ok(collect_into(snapshot, module, identity, declarations))
}

fn collection_storage(
    module: &ast::Module,
    identity: &ModuleIdentity,
    project_domain: Option<&str>,
) -> (usize, usize) {
    use std::mem::size_of;
    let identity_bytes = project_domain.map_or_else(
        || match identity {
            ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::len),
            ModuleIdentity::Project { domain } => domain.len(),
            ModuleIdentity::Core { catalog_digest } => catalog_digest.len(),
            ModuleIdentity::Local { instance, domain }
            | ModuleIdentity::Published { instance, domain } => {
                instance.len().saturating_add(domain.len())
            }
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => bundle_digest.len().saturating_add(domain.len()),
        },
        str::len,
    );
    let mut count = 0usize;
    let mut bytes = 64usize.saturating_add(identity_bytes);
    let mut add = |names: &[&str]| {
        count = count.saturating_add(1);
        bytes = bytes
            .saturating_add(identity_bytes)
            .saturating_add(names.len().saturating_mul(size_of::<String>()));
        for name in names {
            bytes = bytes.saturating_add(name.len());
        }
    };
    for declaration in &module.functions {
        add(&[&declaration.name]);
    }
    for declaration in &module.records {
        add(&[&declaration.name]);
        for field in &declaration.fields {
            add(&[&declaration.name, &field.name]);
        }
    }
    for declaration in &module.variants {
        add(&[&declaration.name]);
        for case in &declaration.cases {
            add(&[&declaration.name, &case.name]);
        }
    }
    for declaration in &module.aliases {
        add(&[&declaration.name]);
    }
    for declaration in &module.rules {
        add(&[&declaration.name]);
    }
    for declaration in &module.nouns {
        add(&[&declaration.name]);
    }
    for declaration in &module.members {
        add(&[&declaration.name]);
    }
    for declaration in &module.constants {
        if let ast::Statement::Let { name, .. } = declaration {
            add(&[name]);
        }
    }
    (count, bytes)
}

fn keyword_before(module: &ast::Module, name: Span, keyword: &str) -> Span {
    let before = module
        .tokens
        .partition_point(|token| token.span.range().end <= name.range().start);
    module.tokens[..before]
        .iter()
        .rev()
        .take_while(|token| !matches!(token.kind, ast::Kind::Newline | ast::Kind::Dedent))
        .find(|token| matches!(&token.kind, ast::Kind::Word(word) if word == keyword))
        .map_or(name, |token| token.span)
}

fn source_row(module: &ast::Module, start: Span) -> Span {
    let mut end = start;
    let first = module
        .tokens
        .partition_point(|token| token.span.range().start < start.range().start);
    // Layout tokens at a declaration boundary can share its first byte. Start
    // from the first written token so an earlier block's Dedent is not its end.
    for token in module.tokens[first..]
        .iter()
        .skip_while(|token| token.span.range().is_empty())
    {
        if matches!(
            token.kind,
            ast::Kind::Newline | ast::Kind::Dedent | ast::Kind::Eof
        ) {
            break;
        }
        end = token.span;
    }
    start.join(end).unwrap_or(start)
}

pub(crate) fn check(owners: Vec<SourceOwnership>) -> Result<Arc<SourceOwnershipTable>, Diagnostic> {
    SourceOwnershipTable::new(owners)
        .map(Arc::new)
        .map_err(|error| error.diagnostic())
}

pub(crate) fn check_with_remaining(
    owners: Vec<SourceOwnership>,
    maximum: usize,
) -> Result<Arc<SourceOwnershipTable>, Diagnostic> {
    let control = 2 * std::mem::size_of::<usize>();
    let Some(remaining) = maximum.checked_sub(control) else {
        return Err(rava_core::VerificationError::new(
            rava_core::verification::Check::SourceOwnershipBudgetExceeded,
        )
        .budget("source ownership metadata bytes", maximum, control)
        .diagnostic());
    };
    SourceOwnershipTable::new_with_metadata_limit(owners, remaining)
        .map(Arc::new)
        .map_err(|error| error.diagnostic())
}

pub(crate) fn check_standalone_with_example(
    mut owners: Vec<SourceOwnership>,
    maximum: usize,
) -> Result<Arc<SourceOwnershipTable>, Diagnostic> {
    let generated = owners.pop().expect("prepared example owner");
    let at = generated.snapshot.span(0..0).expect("generated source");
    let control = 2 * std::mem::size_of::<usize>();
    let remaining = maximum.checked_sub(control).ok_or_else(|| {
        rava_core::VerificationError::new(
            rava_core::verification::Check::SourceOwnershipBudgetExceeded,
        )
        .budget("example ownership metadata bytes", maximum, control)
        .at(at)
        .diagnostic()
    })?;
    SourceOwnershipTable::new_standalone_with_example(owners, generated, remaining)
        .map(Arc::new)
        .map_err(|e| e.at(at).diagnostic())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};

    fn source(text: &str) -> (Arc<SourceSnapshot>, ast::Module) {
        let snapshot = SourceStore::default()
            .add("ownership.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let module = ast::parse(&snapshot).unwrap();
        (snapshot, module)
    }

    #[test]
    fn owner_collection_admits_names_before_copying_and_preserves_mapped_identity() {
        use crate::package::interface::admission::Budget;
        use std::mem::size_of;
        let (snapshot, module) = source(
            "domain Model\npublic type Box has\n  value of Int\nalias PublicBox to Box\nlet answer be 42\npublic def read(from box of Box) ret Int =\n  return box.value\npublic rule positive for Int =\n  it > 0\n",
        );
        let identity = ModuleIdentity::Standalone { domain: None };
        for domain in [None, Some("Model")] {
            let (count, strings) = collection_storage(&module, &identity, domain);
            let expected = strings + count * size_of::<SourceDeclaration>();
            let mut short = Budget::new(expected - 1, snapshot.span(0..0).unwrap());
            assert!(
                collect_with_budget(snapshot.clone(), &module, &identity, domain, &mut short)
                    .is_err()
            );
            // The vector admission fails before its allocation and all name copies.
            assert_eq!(short.used(), strings);
            let mut exact = Budget::new(expected, snapshot.span(0..0).unwrap());
            let admitted =
                collect_with_budget(snapshot.clone(), &module, &identity, domain, &mut exact)
                    .unwrap();
            assert_eq!(admitted.declarations.capacity(), count);
            assert_eq!(exact.used(), expected);
            let mapped = domain.map_or_else(
                || identity.clone(),
                |domain| ModuleIdentity::Project {
                    domain: domain.into(),
                },
            );
            let ordinary = collect(snapshot.clone(), &module, mapped);
            assert_eq!(format!("{admitted:?}"), format!("{ordinary:?}"));
            let rows = vec![admitted];
            assert_eq!(
                retained_bytes(&rows).unwrap(),
                expected + rows.capacity() * size_of::<SourceOwnership>()
            );
        }
    }
    #[test]
    fn standalone_ownership_reserves_its_arc_at_the_exact_boundary() {
        let input = || {
            let (snapshot, module) = source("def main() ret Int =\n  return 42\n");
            vec![collect(
                snapshot,
                &module,
                ModuleIdentity::Standalone { domain: None },
            )]
        };
        let table = SourceOwnershipTable::new(input()).unwrap();
        let total = table.metadata_bytes() + 2 * std::mem::size_of::<usize>();
        assert!(check_with_remaining(input(), total).is_ok());
        assert!(check_with_remaining(input(), total - 1).is_err());
        assert!(check_with_remaining(input(), 0).is_err());
    }

    #[test]
    fn standalone_declarations_keep_original_unicode_crlf_ranges() {
        let (snapshot, module) = source(
            "# café\r\ndomain Model\r\npublic closed type Box has\r\n  value of String\r\n  supports equality using function box key\r\nalias PublicBox to Box\r\nlet name be \"José\"\r\ndef box key(from box of Box) ret String =\r\n  return box.value\r\n",
        );
        let identity = ModuleIdentity::Standalone {
            domain: Some("Model".into()),
        };
        let table = check(vec![collect(snapshot.clone(), &module, identity.clone())]).unwrap();
        assert_eq!(
            table.owner(snapshot.file(), snapshot.revision()),
            Some(&identity)
        );
        for (kind, name, expected) in [
            (SymbolKind::Field, vec!["Box", "value"], "value of String"),
            (
                SymbolKind::Alias,
                vec!["PublicBox"],
                "alias PublicBox to Box",
            ),
            (SymbolKind::Constant, vec!["name"], "let name be \"José\""),
        ] {
            let key = SymbolKey {
                module: identity.clone(),
                kind,
                name: name.into_iter().map(str::to_owned).collect(),
            };
            let declaration = table.declaration(&key).unwrap();
            assert_eq!(
                snapshot.slice(declaration.declaration_span()).unwrap(),
                expected
            );
            assert_eq!(
                declaration.snapshot_ref().content_digest,
                crate::package::hash(snapshot.text().as_bytes())
            );
        }
        let key = SymbolKey {
            module: identity,
            kind: SymbolKind::Function,
            name: vec!["box key".into()],
        };
        let declaration = table.declaration(&key).unwrap();
        assert_eq!(declaration.declaration_span(), module.functions[0].span);
        assert!(
            snapshot
                .slice(declaration.declaration_span())
                .unwrap()
                .contains("return box.value")
        );
    }

    #[test]
    fn private_member_and_case_rows_preserve_complete_written_types() {
        let (snapshot, module) = source(
            "type Data has\n  private amount of Int\n  and supports of String\ntype Choice is either\n  Value with Data\n  or Missing\ndef main() ret Int =\n  return 0\n",
        );
        let identity = ModuleIdentity::Standalone { domain: None };
        let table = check(vec![collect(snapshot.clone(), &module, identity.clone())]).unwrap();
        for (kind, name, expected) in [
            (
                SymbolKind::Field,
                vec!["Data", "amount"],
                "private amount of Int",
            ),
            (SymbolKind::Case, vec!["Choice", "Value"], "Value with Data"),
            (SymbolKind::Case, vec!["Choice", "Missing"], "Missing"),
        ] {
            let key = SymbolKey {
                module: identity.clone(),
                kind,
                name: name.into_iter().map(str::to_owned).collect(),
            };
            assert_eq!(
                snapshot
                    .slice(table.declaration(&key).unwrap().declaration_span())
                    .unwrap(),
                expected
            );
        }
    }

    #[test]
    fn a_written_standard_domain_retains_its_standalone_owner() {
        let (snapshot, module) = source("domain Rava.String\ndef main() ret Int =\n  return 0\n");
        let identity = ModuleIdentity::Standalone {
            domain: module.domain.clone(),
        };
        let table = check(vec![collect(snapshot.clone(), &module, identity.clone())]).unwrap();
        assert_eq!(
            table.owner(snapshot.file(), snapshot.revision()),
            Some(&identity)
        );
    }

    #[test]
    fn identical_bytes_in_distinct_modules_keep_distinct_owners() {
        let text = "def value() ret Int =\n  return 1\n";
        let (left, left_module) = source(text);
        let (right, right_module) = source(text);
        let a = ModuleIdentity::Project { domain: "A".into() };
        let b = ModuleIdentity::Project { domain: "B".into() };
        let table = check(vec![
            collect(left.clone(), &left_module, a.clone()),
            collect(right.clone(), &right_module, b.clone()),
        ])
        .unwrap();
        assert_eq!(table.source_count(), 2);
        assert_eq!(table.owner(left.file(), left.revision()), Some(&a));
        assert_eq!(table.owner(right.file(), right.revision()), Some(&b));
    }

    #[test]
    fn source_duplicates_keep_the_existing_declaration_diagnostic() {
        let (snapshot, _) =
            source("def main() ret Int =\n  return 1\ndef main() ret Int =\n  return 2\n");
        let errors = crate::compile(&snapshot).unwrap_err();
        assert!(errors.iter().any(|error| error.code == "E_SCOPE"));
        assert!(errors.iter().all(|error| error.code != "E_INTERNAL"));
    }

    struct Project(std::path::PathBuf);
    impl Project {
        fn new(model: &str) -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "rava-source-owners-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("model.rava"), model).unwrap();
            std::fs::write(
                path.join("application.rava"),
                "domain Application\nimport Model as Days\ndef main() ret Int =\n  return 0\n",
            )
            .unwrap();
            std::fs::write(path.join("rava.toml"), "[project]\nname = 'source-owners'\nlanguage = '0.0.1'\nunicode = '16.0.0'\nmarkdown = 'commonmark-0.31.2-safe'\n[grants]\n[modules]\nModel = 'model.rava'\nApplication = 'application.rava'\n").unwrap();
            Self(path)
        }
    }
    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn comparison_linking_retains_all_three_placements_and_original_references() {
        for placement in [
            "public closed type Day has\n  ordinal of Int\n  supports order using function day key\n",
            "public closed type Day has\n  ordinal of Int\nDay supports order using function day key\n",
            "public closed type Day has\n  ordinal of Int\nfor Day\n  supports order using function day key\n",
        ] {
            let text = format!(
                "domain Model\n{placement}def day key(from day of Day) ret Int =\n  return day's ordinal\n"
            );
            let fixture = Project::new(&text);
            let package = crate::package::Package::load(&fixture.0.join("rava.toml")).unwrap();
            let (linked, calls) = package.linked_with_standard(true, None).unwrap();
            let source = &package.modules[&rava_source::identity::ModuleIdentity::Project {
                domain: "Model".into(),
            }]
                .source;
            assert_eq!(source.text(), text);
            assert_eq!(linked.comparisons.len(), 1);
            let comparison = &linked.comparisons[0];
            assert_eq!(comparison.target, "Model.Day");
            assert_eq!(comparison.key, "Model.day key");
            assert_eq!(source.slice(comparison.target_span).unwrap(), "Day");
            assert_eq!(source.slice(comparison.key_span).unwrap(), "day key");
            let ownership = calls.source_ownership().unwrap().unwrap();
            let key = &calls.symbols[&(SymbolKind::Function, "Model.day key".into())].key;
            let declaration = ownership.declaration(key).unwrap();
            assert_eq!(
                declaration.owner(),
                &ModuleIdentity::Project {
                    domain: "Model".into()
                }
            );
            assert_eq!(declaration.snapshot().file(), source.file());
            assert_eq!(ownership.source_count(), 2);
        }
    }

    #[test]
    fn duplicate_associations_survive_linking_for_the_shared_semantic_error() {
        let fixture = Project::new(
            "domain Model\nclosed type Day has\n  ordinal of Int\nalias VisibleDay to Day\nDay supports order using function day key\nfor VisibleDay\n  supports equality using function day key\ndef day key(from day of Day) ret Int =\n  return day.ordinal\n",
        );
        let package = crate::package::Package::load(&fixture.0.join("rava.toml")).unwrap();
        let (linked, _) = package.linked_with_standard(true, None).unwrap();
        assert_eq!(linked.comparisons.len(), 2);
        assert_eq!(linked.comparisons[0].target, "Model.Day");
        assert_eq!(linked.comparisons[1].target, "Model.VisibleDay");
        assert_ne!(
            linked.comparisons[0].clause_span,
            linked.comparisons[1].clause_span
        );
        assert!(
            linked
                .comparisons
                .iter()
                .all(|comparison| comparison.key == "Model.day key")
        );
    }
    #[test]
    fn diagnostic_replacement_collects_its_patched_snapshot() {
        let fixture = Project::new("domain Model\npublic def value() ret Int =\n  return 1\n");
        let package = crate::package::Package::load(&fixture.0.join("rava.toml")).unwrap();
        let original = &package.modules[&rava_source::identity::ModuleIdentity::Project {
            domain: "Model".into(),
        }]
            .source;
        let patched = SourceStore::default()
            .add(
                "model.rava",
                "# café\r\ndomain Model\r\npublic def value() ret Int =\r\n  return 42\r\n"
                    .as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let module = rava_syntax::parse(&patched).unwrap();
        let (linked, calls) = package
            .linked_with_standard(false, Some((original.file(), &patched, &module)))
            .unwrap();
        let table = calls.source_ownership().unwrap().unwrap();
        let key = &calls.symbols[&(SymbolKind::Function, "Model.value".into())].key;
        let declaration = table.declaration(key).unwrap();
        assert_eq!(declaration.snapshot_ref().file, patched.file());
        assert_ne!(declaration.snapshot_ref().file, original.file());
        let function = linked
            .functions
            .iter()
            .find(|f| f.name == "Model.value")
            .unwrap();
        assert_eq!(declaration.declaration_span(), function.span);
        assert!(patched.slice(function.span).unwrap().contains("return 42"));
    }
}
