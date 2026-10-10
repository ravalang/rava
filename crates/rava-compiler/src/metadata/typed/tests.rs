use super::*;
use crate::{metadata::admission, package::interface::admission::Budget};
use rava_source::{SourceLimit, SourceStore, identity::SymbolKind};
use std::{cell::RefCell, sync::Arc};

fn text(value: &str) -> String {
    let mut result = String::with_capacity(value.len() + 113);
    result.push_str(value);
    result
}
fn modules() -> Vec<ModuleIdentity> {
    vec![
        ModuleIdentity::Project {
            domain: text("Café"),
        },
        ModuleIdentity::Local {
            instance: text(&"a".repeat(64)),
            domain: text("App"),
        },
        ModuleIdentity::Published {
            instance: text(&"b".repeat(64)),
            domain: text("Library"),
        },
        ModuleIdentity::Standalone { domain: None },
        ModuleIdentity::Standalone {
            domain: Some(text("独立")),
        },
        ModuleIdentity::Core {
            catalog_digest: text(&"c".repeat(64)),
        },
        ModuleIdentity::Standard {
            bundle_digest: text(&"d".repeat(64)),
            domain: text("Rava.String"),
        },
    ]
}
fn key(module: ModuleIdentity, kind: SymbolKind) -> SymbolKey {
    let mut name = Vec::with_capacity(9);
    name.extend([text("café 😀"), text("value")]);
    SymbolKey { module, kind, name }
}
fn forms() -> Vec<InlineType> {
    let modules = modules();
    let parameter = InlineType::Parameter {
        owner: key(modules[1].clone(), SymbolKind::Function),
        ordinal: 3,
    };
    let opaque = InlineType::Opaque { token: 923 };
    let mut arguments = Vec::with_capacity(17);
    arguments.extend([parameter.clone(), opaque.clone()]);
    let named = InlineType::Named {
        declaration: key(modules[2].clone(), SymbolKind::Record),
        arguments,
        opaque: false,
    };
    let hidden = InlineType::Named {
        declaration: key(modules[5].clone(), SymbolKind::Builtin),
        arguments: vec![],
        opaque: true,
    };
    let validated = InlineType::Validated {
        value: Box::new(named.clone()),
        rule: key(modules[0].clone(), SymbolKind::Rule),
        fingerprint: text(&"e".repeat(64)),
    };
    let mut parameters = Vec::with_capacity(73);
    for index in 0..35 {
        parameters.push(InlineParameter {
            label: text(&format!("label {index} 😀")),
            ty: validated.clone(),
        });
    }
    let mut effects = Vec::with_capacity(7);
    effects.extend([text("Clock"), text("Console")]);
    let function = InlineType::Function {
        parameters,
        result: Box::new(hidden.clone()),
        effects,
    };
    vec![parameter, opaque, named, hidden, validated, function]
}
fn module_heap(value: &ModuleIdentity) -> usize {
    match value {
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::capacity),
        ModuleIdentity::Project { domain } => domain.capacity(),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => instance.capacity() + domain.capacity(),
        ModuleIdentity::Core { catalog_digest } => catalog_digest.capacity(),
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => bundle_digest.capacity() + domain.capacity(),
    }
}
fn key_heap(value: &SymbolKey) -> usize {
    module_heap(&value.module)
        + value.name.capacity() * size_of::<String>()
        + value.name.iter().map(String::capacity).sum::<usize>()
}
fn form_heap(value: &InlineType) -> usize {
    match value {
        InlineType::Named {
            declaration,
            arguments,
            ..
        } => {
            key_heap(declaration)
                + arguments.capacity() * size_of::<InlineType>()
                + arguments.iter().map(form_heap).sum::<usize>()
        }
        InlineType::Parameter { owner, .. } => key_heap(owner),
        InlineType::Function {
            parameters,
            result,
            effects,
        } => {
            parameters.capacity() * size_of::<InlineParameter>()
                + parameters
                    .iter()
                    .map(|parameter| parameter.label.capacity() + form_heap(&parameter.ty))
                    .sum::<usize>()
                + size_of::<InlineType>()
                + form_heap(result)
                + effects.capacity() * size_of::<String>()
                + effects.iter().map(String::capacity).sum::<usize>()
        }
        InlineType::Validated {
            value,
            rule,
            fingerprint,
        } => size_of::<InlineType>() + form_heap(value) + key_heap(rule) + fingerprint.capacity(),
        InlineType::Opaque { .. } => 0,
    }
}
fn source() -> Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add(
            "/typed-receipt.rava",
            b"# original\n",
            SourceLimit::default(),
        )
        .unwrap()
}
fn verify<T: TypedMetadata + std::fmt::Debug + Eq>(value: &T, heap: impl Fn(&T) -> usize) {
    let source = source();
    let at = source.span(2..10).unwrap();
    let baseline = 4096 + size_of::<T>() + heap(value);
    let mut first = Budget::new(32 * 1024 * 1024, at);
    first.reserve(baseline).unwrap();
    let clone = admission::copy(Some(&RefCell::new(&mut first)), value).unwrap();
    let retained = heap(&clone);
    assert_eq!(first.used(), baseline + retained);
    assert_eq!(
        first.peak(),
        baseline + typed_metadata_workspace_bytes() + retained
    );
    assert_eq!(clone, value.clone());
    assert_eq!(typed_metadata_heap_storage(&clone, retained), Ok(retained));
    assert_eq!(
        typed_metadata_heap_storage(value, usize::MAX),
        Ok(heap(value))
    );
    if retained != 0 {
        assert!(typed_metadata_heap_storage(&clone, retained - 1).is_err());
    }
    let encode = |value: &T| {
        crate::metadata::canonical_json(
            &serde_json::to_value(value).unwrap(),
            crate::metadata::MAX_EXPORT_BYTES,
        )
        .unwrap()
    };
    assert_eq!(encode(&clone), encode(value));
    let peak = first.peak();
    let mut exact = Budget::new(peak, at);
    exact.reserve(baseline).unwrap();
    let second = admission::copy(Some(&RefCell::new(&mut exact)), value).unwrap();
    assert_eq!(second, clone);
    let mut short = Budget::new(peak - 1, at);
    short.reserve(baseline).unwrap();
    let refusal = admission::copy(Some(&RefCell::new(&mut short)), value).unwrap_err();
    assert_eq!(
        short.used(),
        baseline,
        "failed staged controls are released"
    );
    assert_eq!(refusal.code, "E_METADATA");
    assert_eq!(
        refusal.explanation.as_ref().unwrap().reason,
        rava_source::diagnostic::Reason::MetadataLimit
    );
    assert_eq!(refusal.labels[0].span, at);
}

#[test]
fn every_owner_key_and_type_variant_has_actual_heap_and_complete_clone_parity() {
    for module in modules() {
        verify(&module, module_heap);
        verify(&key(module, SymbolKind::Field), key_heap);
    }
    for form in forms() {
        verify(&form, form_heap);
    }
}

#[test]
fn clone_and_guard_workspace_cover_the_bounded_control_inventory() {
    let expected = size_of::<Heap<'static>>()
        + size_of::<Copy<'static>>()
        + FRAMES * (size_of::<CloneOwners>() + size_of::<ChildCursors>())
        + FRAMES * (size_of::<GuardCompound>() + size_of::<ChildCursors>())
        + size_of::<[usize; 8]>();
    assert_eq!(typed_metadata_workspace_bytes(), expected);
    assert!(expected > FRAMES * size_of::<InlineType>());
}

#[test]
fn late_capacity_checkpoint_refusal_drops_staging_and_preserves_original_owners() {
    let form = forms().pop().unwrap();
    let InlineType::Function { parameters, .. } = &form else {
        panic!()
    };
    let original = parameters.as_ptr();
    let original_label = parameters[0].label.as_ptr();
    let source = source();
    let mut budget = Budget::new(32 * 1024 * 1024, source.span(0..0).unwrap());
    let baseline = 701 + size_of::<InlineType>() + form_heap(&form);
    budget.reserve(baseline).unwrap();
    let calls = std::cell::Cell::new(0);
    let cell = RefCell::new(&mut budget);
    let failure = || cell.borrow().failure(32 * 1024 * 1024 + 1);
    let result = copy_typed_metadata(
        &form,
        &mut |bytes| {
            calls.set(calls.get() + 1);
            if calls.get() == 25 {
                return Err(failure());
            }
            cell.borrow_mut().reserve(bytes)
        },
        &mut |bytes| cell.borrow_mut().release(bytes),
        &failure,
    );
    assert!(result.is_err());
    assert_eq!(calls.get(), 25);
    assert_eq!(cell.borrow().used(), baseline);
    assert_eq!(parameters.as_ptr(), original);
    assert_eq!(parameters[0].label.as_ptr(), original_label);
    assert_eq!(form, form.clone());
}

#[test]
fn existing_depth_and_encoding_guards_precede_typed_clone_allocation() {
    let source = source();
    let at = source.span(0..0).unwrap();
    let mut deep = InlineType::Opaque { token: 1 };
    for _ in 0..130 {
        deep = InlineType::Validated {
            value: Box::new(deep),
            rule: key(modules()[0].clone(), SymbolKind::Rule),
            fingerprint: "a".repeat(64),
        };
    }
    let mut wide = key(modules()[0].clone(), SymbolKind::Record);
    wide.name[0] = "é".repeat(crate::metadata::MAX_EXPORT_BYTES / 6 + 1);
    for value in [
        deep,
        InlineType::Named {
            declaration: wide,
            arguments: vec![],
            opaque: false,
        },
    ] {
        let mut budget = Budget::new(32 * 1024 * 1024, at);
        let baseline = 911 + size_of::<InlineType>() + form_heap(&value);
        budget.reserve(baseline).unwrap();
        assert!(admission::copy(Some(&RefCell::new(&mut budget)), &value).is_err());
        assert_eq!(budget.used(), baseline);
        assert_eq!(admission::copy(None, &value).unwrap(), value);
    }
}
