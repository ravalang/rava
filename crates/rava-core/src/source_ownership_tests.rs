use super::*;
use crate::{RecordId, VariantId, verification::Check};
use rava_source::{SourceLimit, SourceStore};
#[path = "source_ownership_tests/bounded.rs"]
mod bounded;
#[path = "source_ownership_tests/query.rs"]
mod query;

fn snapshot(store: &mut SourceStore, name: &str, text: &str) -> Arc<SourceSnapshot> {
    store
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn owner(snapshot: Arc<SourceSnapshot>, domain: &str) -> SourceOwnership {
    SourceOwnership {
        content_digest: format!("{:x}", Sha256::digest(snapshot.text().as_bytes())),
        snapshot,
        module: ModuleIdentity::Project {
            domain: domain.into(),
        },
        declarations: Vec::new(),
    }
}
fn declaration(
    source: &SourceOwnership,
    kind: SymbolKind,
    name: &str,
    range: std::ops::Range<usize>,
) -> SourceDeclaration {
    SourceDeclaration {
        key: SymbolKey {
            module: source.module.clone(),
            kind,
            name: vec![name.into()],
        },
        kind,
        declaration_span: source.snapshot.span(range).unwrap(),
    }
}
fn fixture() -> (SourceStore, SourceOwnership, SymbolKey) {
    let mut store = SourceStore::default();
    let file = snapshot(
        &mut store,
        "domain.rava",
        "// á\r\ndef día(value of Int) ret Int =\r\n  return value\r\n",
    );
    let mut source = owner(file, "Example");
    let function = declaration(
        &source,
        SymbolKind::Function,
        "día",
        7..source.snapshot.text().len(),
    );
    let key = function.key.clone();
    source.declarations.push(function);
    (store, source, key)
}
fn origin(table: &SourceOwnershipTable, key: &SymbolKey) -> SourceFunctionOrigin {
    let declaration = table.declaration(key).unwrap();
    SourceFunctionOrigin {
        declaration: key.clone(),
        type_arguments: Vec::new(),
        derivation: SourceDerivation::Body,
        source: declaration.snapshot_ref(),
        declaration_span: declaration.declaration_span(),
    }
}
fn failure(sources: Vec<SourceOwnership>) -> VerificationError {
    SourceOwnershipTable::new(sources).unwrap_err()
}

#[test]
fn checked_lookup_retains_exact_unicode_crlf_and_original_revision() {
    let (mut store, source, key) = fixture();
    let file = source.snapshot.clone();
    let table = SourceOwnershipTable::new(vec![source]).unwrap();
    let checked = table.declaration(&key).unwrap();
    assert_eq!(checked.owner(), &key.module);
    assert_eq!(table.owner(file.file(), file.revision()), Some(&key.module));
    assert_eq!(
        checked
            .snapshot()
            .slice(checked.declaration_span())
            .unwrap(),
        "def día(value of Int) ret Int =\r\n  return value\r\n"
    );
    assert_eq!(checked.kind(), SymbolKind::Function);
    assert_eq!(table.source_count(), 1);
    assert_eq!(table.declaration_count(), 1);
    let revised = store
        .revise(
            file.file(),
            b"def changed() ret Int =\n  return 1\n",
            SourceLimit::default(),
        )
        .unwrap();
    assert!(table.owner(revised.file(), revised.revision()).is_none());
    assert_eq!(checked.snapshot().revision(), file.revision());
    assert_eq!(checked.snapshot().text(), file.text());
}

#[test]
fn equal_bytes_in_distinct_files_keep_distinct_owners() {
    let mut store = SourceStore::default();
    let a = snapshot(&mut store, "same", "def same() ret Int =\n  return 1\n");
    let b = snapshot(&mut store, "same", a.text());
    let first = owner(a.clone(), "First");
    let second = owner(b.clone(), "Second");
    assert_eq!(first.content_digest, second.content_digest);
    let table = SourceOwnershipTable::new(vec![first, second]).unwrap();
    assert_eq!(
        table.owner(a.file(), a.revision()),
        Some(&ModuleIdentity::Project {
            domain: "First".into()
        })
    );
    assert_eq!(
        table.owner(b.file(), b.revision()),
        Some(&ModuleIdentity::Project {
            domain: "Second".into()
        })
    );
}

#[test]
fn source_digests_and_unique_snapshot_module_declaration_ownership_are_checked() {
    let (mut store, source, _) = fixture();
    let mut wrong = source.clone();
    wrong.content_digest = "0".repeat(64);
    assert_eq!(
        failure(vec![wrong]).1.check,
        Check::SourceContentDigestMismatch
    );
    let mut wrong = source.clone();
    wrong.content_digest = "A".repeat(64);
    assert_eq!(
        failure(vec![wrong]).1.check,
        Check::SourceContentDigestMismatch
    );
    let mut other_owner = source.clone();
    other_owner.module = ModuleIdentity::Project {
        domain: "Other".into(),
    };
    other_owner.declarations.clear();
    assert_eq!(
        failure(vec![source.clone(), other_owner]).1.check,
        Check::DuplicateSourceOwnership
    );
    let mut same_owner = source.clone();
    same_owner.snapshot = snapshot(&mut store, "second.rava", source.snapshot.text());
    same_owner.declarations.clear();
    assert_eq!(
        failure(vec![source.clone(), same_owner]).1.check,
        Check::DuplicateSourceModuleOwner
    );
    let mut duplicate = source.clone();
    duplicate
        .declarations
        .push(duplicate.declarations[0].clone());
    let error = failure(vec![duplicate]);
    assert_eq!(error.1.check, Check::DuplicateSourceDeclaration);
    assert_eq!(error.1.span, Some(source.declarations[0].declaration_span));
}

#[test]
fn source_owners_use_existing_identity_meanings_and_exclude_catalogs() {
    let (_, source, _) = fixture();
    for module in [
        ModuleIdentity::Standalone { domain: None },
        ModuleIdentity::Standalone {
            domain: Some("Example".into()),
        },
        ModuleIdentity::Standard {
            bundle_digest: "a".repeat(64),
            domain: "Rava.Example".into(),
        },
    ] {
        let mut source = source.clone();
        source.module = module.clone();
        source.declarations[0].key.module = module;
        assert!(SourceOwnershipTable::new(vec![source]).is_ok());
    }
    for module in [
        ModuleIdentity::Project {
            domain: String::new(),
        },
        ModuleIdentity::Project {
            domain: "Bad\nDomain".into(),
        },
        ModuleIdentity::Standard {
            bundle_digest: "a".repeat(64),
            domain: "Foreign.Example".into(),
        },
        ModuleIdentity::Standard {
            bundle_digest: "BAD".into(),
            domain: "Rava.Example".into(),
        },
    ] {
        let mut source = source.clone();
        source.module = module;
        source.declarations.clear();
        assert_eq!(failure(vec![source]).1.check, Check::InvalidSourceOwner);
    }
    let mut core = source;
    core.module = ModuleIdentity::Core {
        catalog_digest: "a".repeat(64),
    };
    core.declarations.clear();
    assert_eq!(
        failure(vec![core]).1.check,
        Check::CoreCatalogCannotOwnSource
    );
}

#[test]
fn declaration_kind_name_module_and_original_nonempty_ranges_are_checked() {
    let (mut store, source, _) = fixture();
    let span = source.declarations[0].declaration_span;
    for mode in 0..7 {
        let mut source = source.clone();
        let d = &mut source.declarations[0];
        match mode {
            0 => d.kind = SymbolKind::Record,
            1 => d.key.name.clear(),
            2 => d.key.name.push("second".into()),
            3 => d.key.name[0] = "bad\nname".into(),
            4 => {
                d.kind = SymbolKind::Builtin;
                d.key.kind = SymbolKind::Builtin;
            }
            5 => {
                d.kind = SymbolKind::Field;
                d.key.kind = SymbolKind::Field;
            }
            _ => {
                d.kind = SymbolKind::Case;
                d.key.kind = SymbolKind::Case;
            }
        }
        let error = failure(vec![source]);
        assert_eq!(
            error.1.check,
            Check::InvalidSourceDeclarationIdentity,
            "mode {mode}"
        );
        assert_eq!(error.1.span, Some(span));
    }
    let mut wrong = source.clone();
    wrong.declarations[0].key.module = ModuleIdentity::Project {
        domain: "Other".into(),
    };
    assert_eq!(
        failure(vec![wrong]).1.check,
        Check::SourceDeclarationOwnerMismatch
    );
    let mut empty = source.clone();
    empty.declarations[0].declaration_span = span.start_anchor();
    assert_eq!(
        failure(vec![empty]).1.check,
        Check::InvalidSourceDeclarationSpan
    );
    let other = snapshot(&mut store, "other.rava", source.snapshot.text());
    let mut foreign = source.clone();
    foreign.declarations[0].declaration_span = other.span(span.range()).unwrap();
    assert_eq!(
        failure(vec![foreign]).1.check,
        Check::InvalidSourceDeclarationSpan
    );
    let revised = store
        .revise(
            source.snapshot.file(),
            source.snapshot.text().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let mut stale = source;
    stale.snapshot = revised;
    assert_eq!(
        failure(vec![stale]).1.check,
        Check::InvalidSourceDeclarationSpan
    );
}

#[test]
fn all_authored_declaration_kinds_have_canonical_component_shapes() {
    let (_, mut source, _) = fixture();
    source.declarations.clear();
    for (i, kind) in [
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
    ]
    .into_iter()
    .enumerate()
    {
        let mut value = declaration(
            &source,
            kind,
            &format!("Name{i}"),
            7..source.snapshot.text().len(),
        );
        if matches!(kind, SymbolKind::Field | SymbolKind::Case) {
            value.key.name.push("member".into());
        }
        source.declarations.push(value);
    }
    assert_eq!(
        SourceOwnershipTable::new(vec![source])
            .unwrap()
            .declaration_count(),
        10
    );
}

#[test]
fn function_origins_preserve_generic_and_lifted_source_ownership() {
    let (_, source, key) = fixture();
    let table = SourceOwnershipTable::new(vec![source]).unwrap();
    let mut value = origin(&table, &key);
    value.type_arguments = vec![Type::Int, Type::String];
    let checked = table
        .verify_function_origin(&value, value.declaration_span, &[], &[])
        .unwrap();
    assert_eq!(checked.owner(), &key.module);
    assert_eq!(checked.origin().type_arguments, [Type::Int, Type::String]);
    let span = table
        .declaration(&key)
        .unwrap()
        .snapshot()
        .span(42..54)
        .unwrap();
    for derivation in [
        SourceDerivation::Lambda { ordinal: 0 },
        SourceDerivation::SourceLowering {
            ordinal: MAX_FUNCTIONS - 1,
        },
    ] {
        value.derivation = derivation;
        let checked = table
            .verify_function_origin(&value, span, &[], &[])
            .unwrap();
        assert_eq!(checked.owner(), &key.module);
        assert_eq!(checked.function_span(), span);
        assert_eq!(checked.declaration().key(), &key);
    }
}

#[test]
fn function_origin_cannot_substitute_source_revision_key_owner_or_span() {
    let (mut store, source, key) = fixture();
    let file = source.snapshot.clone();
    let other = snapshot(&mut store, "other", file.text());
    let revised = store
        .revise(file.file(), file.text().as_bytes(), SourceLimit::default())
        .unwrap();
    let table = SourceOwnershipTable::new(vec![source]).unwrap();
    let original = origin(&table, &key);
    for mode in 0..7 {
        let mut value = original.clone();
        match mode {
            0 => value.source.file = other.file(),
            1 => value.source.revision = revised.revision(),
            2 => value.source.content_digest = "0".repeat(64),
            3 => value.declaration_span = value.declaration_span.start_anchor(),
            4 => value.declaration_span = other.span(value.declaration_span.range()).unwrap(),
            5 => {
                value.declaration.module = ModuleIdentity::Project {
                    domain: "Other".into(),
                }
            }
            _ => value.declaration.name = vec!["missing".into()],
        }
        let error = table
            .verify_function_origin(&value, original.declaration_span, &[], &[])
            .unwrap_err();
        assert_eq!(
            error.1.check,
            if mode >= 5 {
                Check::SourceFunctionDeclarationMissing
            } else {
                Check::SourceFunctionDeclarationMismatch
            }
        );
    }
}

#[test]
fn source_function_requires_collected_function_kind_and_real_derivation_region() {
    let (mut store, mut source, key) = fixture();
    let record = declaration(&source, SymbolKind::Record, "Record", 0..5);
    let record_key = record.key.clone();
    source.declarations.push(record);
    let other = snapshot(&mut store, "other", source.snapshot.text());
    let table = SourceOwnershipTable::new(vec![source]).unwrap();
    let mut value = origin(&table, &record_key);
    assert_eq!(
        table
            .verify_function_origin(&value, value.declaration_span, &[], &[])
            .unwrap_err()
            .1
            .check,
        Check::SourceFunctionDeclarationMismatch
    );
    value = origin(&table, &key);
    let function = table.declaration(&key).unwrap();
    let part = function.snapshot().span(42..54).unwrap();
    assert_eq!(
        table
            .verify_function_origin(&value, part, &[], &[])
            .unwrap_err()
            .1
            .check,
        Check::SourceFunctionDerivationMismatch
    );
    for derivation in [
        SourceDerivation::Lambda { ordinal: 0 },
        SourceDerivation::SourceLowering { ordinal: 0 },
    ] {
        value.derivation = derivation;
        for span in [
            part.start_anchor(),
            function.snapshot().span(0..5).unwrap(),
            other.span(part.range()).unwrap(),
        ] {
            let error = table
                .verify_function_origin(&value, span, &[], &[])
                .unwrap_err();
            assert_eq!(error.1.check, Check::SourceFunctionDerivationMismatch);
            assert_eq!(error.1.span, Some(function.declaration_span()));
        }
    }
}

#[test]
fn origin_argument_and_ordinal_limits_use_core_layout_validity() {
    let (_, source, key) = fixture();
    let table = SourceOwnershipTable::new(vec![source]).unwrap();
    let mut value = origin(&table, &key);
    let span = value.declaration_span;
    value.type_arguments = vec![Type::Int; MAX_PARAMETERS];
    assert!(table.verify_function_origin(&value, span, &[], &[]).is_ok());
    value.type_arguments.push(Type::Int);
    let error = table
        .verify_function_origin(&value, span, &[], &[])
        .unwrap_err();
    assert_eq!(
        error.1.budget,
        Some((
            "source function type arguments".into(),
            MAX_PARAMETERS,
            MAX_PARAMETERS + 1
        ))
    );
    value.type_arguments = vec![Type::Record(RecordId(0)), Type::Variant(VariantId(0))];
    let records = vec![RecordType {
        name: "Example".into(),
        fields: vec![],
        span,
    }];
    let variants = vec![VariantType {
        name: "Choice".into(),
        cases: vec![],
        span,
    }];
    assert!(
        table
            .verify_function_origin(&value, span, &records, &variants)
            .is_ok()
    );
    assert_eq!(
        table
            .verify_function_origin(&value, span, &[], &variants)
            .unwrap_err()
            .1
            .check,
        Check::SourceFunctionTypeArgumentInvalid
    );
    assert_eq!(
        table
            .verify_function_origin(&value, span, &records, &[])
            .unwrap_err()
            .1
            .check,
        Check::SourceFunctionTypeArgumentInvalid
    );
    value.type_arguments.clear();
    for derivation in [
        SourceDerivation::Lambda {
            ordinal: MAX_FUNCTIONS,
        },
        SourceDerivation::SourceLowering {
            ordinal: usize::MAX,
        },
    ] {
        value.derivation = derivation;
        let error = table
            .verify_function_origin(&value, span, &[], &[])
            .unwrap_err();
        assert_eq!(error.1.check, Check::SourceOwnershipBudgetExceeded);
        assert_eq!(error.1.budget.as_ref().unwrap().1, MAX_FUNCTIONS);
    }
}

#[test]
fn admission_preflights_exact_fact_and_metadata_boundaries() {
    let (_, source, _) = fixture();
    let bytes = SourceOwnershipTable::new(vec![source.clone()])
        .unwrap()
        .metadata_bytes();
    assert!(SourceOwnershipTable::admit(vec![source.clone()], 2, bytes).is_ok());
    let error = SourceOwnershipTable::admit(vec![source.clone()], 1, bytes).unwrap_err();
    assert_eq!(
        error.1.budget,
        Some(("source ownership facts".into(), 1, 2))
    );
    let error = SourceOwnershipTable::admit(vec![source.clone()], 2, bytes - 1).unwrap_err();
    assert_eq!(
        error.1.budget,
        Some(("source ownership metadata bytes".into(), bytes - 1, bytes))
    );
    let mut total = MAX_SCHEMA_BYTES - 1;
    assert!(add_bytes(&mut total, 1, MAX_SCHEMA_BYTES).is_ok());
    assert_eq!(
        add_bytes(&mut total, 1, MAX_SCHEMA_BYTES)
            .unwrap_err()
            .1
            .budget,
        Some((
            "source ownership metadata bytes".into(),
            MAX_SCHEMA_BYTES,
            MAX_SCHEMA_BYTES + 1
        ))
    );
    let mut bytes = usize::MAX;
    assert!(add_bytes(&mut bytes, 1, MAX_SCHEMA_BYTES).is_err());
    assert_eq!(MAX_SEMANTIC_FACTS, 262_144);
    assert_eq!(MAX_SCHEMA_BYTES, 1_048_576);
    assert!(SourceOwnershipTable::new(Vec::new()).is_ok());
}

#[test]
fn identity_byte_ceiling_accepts_exact_boundary_and_rejects_one_more() {
    let (_, mut source, _) = fixture();
    source.declarations[0].key.name[0] = "x".repeat(IDENTITY_BYTES - "Example".len());
    assert!(SourceOwnershipTable::new(vec![source.clone()]).is_ok());
    source.declarations[0].key.name[0].push('x');
    let error = failure(vec![source]);
    assert_eq!(error.1.check, Check::SourceOwnershipBudgetExceeded);
    assert_eq!(
        error.1.budget,
        Some((
            "source declaration identity bytes".into(),
            IDENTITY_BYTES,
            IDENTITY_BYTES + 1
        ))
    );
}
