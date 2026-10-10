use super::*;

const DOMAINS: &[&str] = &["Rava.Arguments", "Rava.String"];

#[test]
fn captured_standard_multiword_calls_and_private_kernel_join_without_bodies() {
    let root = "domain App\nimport Rava.String as Strings\nimport Rava.Arguments as Args\npublic def preserve(value of Args.Arguments) ret Args.Arguments =\n  return value\npublic def answer() ret Nat =\n  return call Strings.scalar count(of: \"é\")\n";
    let modules = graph(root, "domain Child\n", None, DOMAINS);
    with_row(&modules, |routes, imports, _, extra| {
        let linked = LinkedRow::new(routes, imports, extra).unwrap();
        assert_eq!(linked.module().functions.len(), 2);
        assert!(linked.calls().entries.is_empty());
        let argument = &linked.calls().declarations[crate::standard_intrinsics::ARGUMENTS_KERNEL];
        assert!(
            matches!(&argument.key.module, ModuleIdentity::Standard { domain, bundle_digest }
            if domain == "Rava.Arguments" && bundle_digest == rava_stdlib::BUNDLE_DIGEST)
        );
        assert_eq!(argument.key.kind, SymbolKind::Builtin);
        assert!(!argument.public);
        assert!(
            !linked
                .calls()
                .linked_symbols
                .as_ref()
                .unwrap()
                .entries()
                .any(|(_, key)| key.kind == SymbolKind::Builtin)
        );
        let selected: Vec<_> = imports
            .source_modules()
            .iter()
            .filter_map(|source| source.owner().domain())
            .collect();
        assert_eq!(
            selected,
            ["Child", "Empty", "Rava.Arguments", "Rava.String"]
        );
        let local_file = routes.plan().sources()[0].source.file();
        let target = return_call(linked.module(), local_file);
        let selected = linked
            .calls()
            .linked_symbols
            .as_ref()
            .unwrap()
            .key(target)
            .unwrap();
        assert_eq!(selected.name, ["scalar count"]);
        assert!(
            matches!(&selected.module, ModuleIdentity::Standard { domain, .. } if domain == "Rava.String")
        );
        gate(routes, imports, &linked, extra);

        let original = routes.plan().sources()[0].source;
        let ordinary = crate::package::Package::from_immutable_standalone(
            Arc::new(original.clone()),
            Some("App"),
            standard_support::inputs(DOMAINS),
            configuration(None),
            extra,
        )
        .unwrap();
        let (module, calls) = ordinary.linked_with_standard(true, None).unwrap();
        let ordinary_target = return_call(&module, local_file);
        let ordinary_key = calls.symbols[&(SymbolKind::Function, ordinary_target.into())]
            .key
            .clone();
        assert_eq!(&ordinary_key, selected);
    });
}

fn return_call(module: &rava_syntax::Module, local_file: rava_source::FileId) -> &str {
    module
        .functions
        .iter()
        .filter(|function| function.span.file() == local_file)
        .find_map(|function| {
            function.statements.iter().find_map(|statement| {
                if let rava_syntax::Statement::Return(value) = statement
                    && let rava_syntax::ExprKind::Call { name, .. } = &value.kind
                {
                    Some(name.as_str())
                } else {
                    None
                }
            })
        })
        .unwrap()
}

#[test]
fn written_kernel_and_intrinsic_names_preserve_standard_namespace_refusals() {
    for declaration in [
        "public def preserve(value of Args.KernelArguments) ret Int =\n  return 1\n",
        "public def answer() ret Int =\n  return call Strings._rava_string_scalar_count(of: \"é\")\n",
    ] {
        let root = format!(
            "domain App\nimport Rava.String as Strings\nimport Rava.Arguments as Args\n{declaration}"
        );
        let modules = graph(&root, "domain Child\n", None, DOMAINS);
        with_row(&modules, |routes, imports, store, extra| {
            let store_bytes = store.metadata_bytes();
            let error = LinkedRow::new(routes, imports, extra).err().unwrap();
            assert_eq!(error.code, "E_SCOPE");
            assert_eq!(
                error.explanation.as_ref().unwrap().reason,
                Reason::PackageName
            );
            validate(&error, &modules);
            assert_eq!(store.metadata_bytes(), store_bytes);
        });
    }
}

#[test]
fn local_lookalike_keeps_local_function_authority() {
    let root = "domain App\npublic def _rava_string_scalar_count(of value of String) ret Nat =\n  return 0\npublic def answer() ret Nat =\n  return call _rava_string_scalar_count(of: \"é\")\n";
    let modules = graph(root, "domain Child\n", None, &["Rava.String"]);
    with_row(&modules, |routes, imports, _, extra| {
        let linked = LinkedRow::new(routes, imports, extra).unwrap();
        assert!(linked.calls().entries.is_empty());
        let name = return_call(linked.module(), routes.plan().sources()[0].source.file());
        let key = linked
            .calls()
            .linked_symbols
            .as_ref()
            .unwrap()
            .key(name)
            .unwrap();
        assert!(matches!(&key.module, ModuleIdentity::Local { domain, .. } if domain == "App"));
        assert_eq!(key.name, ["_rava_string_scalar_count"]);
        gate(routes, imports, &linked, extra);
    });
}
