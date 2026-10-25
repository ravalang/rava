use super::*;
use rava_syntax::{ExprKind, Statement, Type};

fn spelling<'a>(linked: &'a LinkedRow, kind: SymbolKind, name: &str) -> &'a str {
    linked
        .calls()
        .linked_symbols
        .as_ref()
        .unwrap()
        .entries()
        .find_map(|(spelling, key)| {
            (key.kind == kind && key.name == [name] && key.module.domain() == Some("App"))
                .then_some(spelling)
        })
        .unwrap()
}

#[test]
fn recursive_generic_validated_and_comparison_names_retain_local_authority() {
    let root = "domain App\nimport Library.Child as Lib\npublic type Node has\n  next of Option of Node\npublic type Box with any T has\n  item of T\npublic closed type Token has\n  code of Int\n  supports order using function key\nrule positive for Int =\n  it > 0\nalias Positive to Validated of Int by positive\ndef key(from token of Token) ret Int =\n  return token.code\ndef first() ret Int =\n  return 1\ndef second() ret Int =\n  return 2\npublic def ordered() ret Int =\n  return call first() minus call second()\npublic def preserve(value of Positive) ret Positive =\n  return value\n";
    let modules = graph(root, CHILD, None, &[]);
    with_row(&modules, |routes, imports, _, extra| {
        let linked = LinkedRow::new(routes, imports, extra).unwrap();
        let module = linked.module();
        let node = spelling(&linked, SymbolKind::Record, "Node");
        let record = module
            .records
            .iter()
            .find(|record| record.name == node)
            .unwrap();
        let Type::Applied(next) = &record.fields[0].ty else {
            panic!("recursive Option")
        };
        assert_eq!(next.name, "Option");
        assert!(matches!(&next.arguments[0], Type::Named(value) if value.name == node));
        let box_name = spelling(&linked, SymbolKind::Record, "Box");
        let generic = module
            .records
            .iter()
            .find(|record| record.name == box_name)
            .unwrap();
        assert_eq!(generic.generics[0].name, "T");
        assert!(matches!(&generic.fields[0].ty, Type::Named(value) if value.name == "T"));
        let rule = spelling(&linked, SymbolKind::Rule, "positive");
        let alias = module
            .aliases
            .iter()
            .find(|alias| alias.name == spelling(&linked, SymbolKind::Alias, "Positive"))
            .unwrap();
        assert!(
            matches!(&alias.target, Type::Applied(value) if value.name == format!("$Validated:{rule}"))
        );
        assert!(!linked.calls().symbols[&(SymbolKind::Rule, rule.into())].public);
        let comparison = &module.comparisons[0];
        assert_eq!(
            comparison.target,
            spelling(&linked, SymbolKind::Record, "Token")
        );
        assert_eq!(
            comparison.key,
            spelling(&linked, SymbolKind::Function, "key")
        );
        let source = routes.plan().sources()[0].source;
        assert_eq!(source.slice(comparison.target_span).unwrap(), "Token");
        assert_eq!(source.slice(comparison.key_span).unwrap(), "key");
        let ordered = module
            .functions
            .iter()
            .find(|function| function.name == spelling(&linked, SymbolKind::Function, "ordered"))
            .unwrap();
        let Statement::Return(expression) = &ordered.statements[0] else {
            panic!("ordered return")
        };
        let ExprKind::Binary(rava_syntax::Binary::Subtract, first, second) = &expression.kind
        else {
            panic!("ordered subtraction")
        };
        assert!(
            matches!(&first.kind, ExprKind::Call { name, .. } if name == spelling(&linked, SymbolKind::Function, "first"))
        );
        assert!(
            matches!(&second.kind, ExprKind::Call { name, .. } if name == spelling(&linked, SymbolKind::Function, "second"))
        );
        assert!(first.span.range().start < second.span.range().start);
        gate(routes, imports, &linked, extra);
    });
}

#[test]
fn embedded_literals_join_original_fragments_and_exact_imported_component_names() {
    let child = include_str!("../../../../../../../../examples/packages/markup/cards.rava")
        .replacen("domain Cards", "domain Child", 1);
    let root = "domain App\nimport Library.Child as Cards\npublic def page(title of String) ret Ui =\n  return jsx\"\"\"<Cards.Card title=\"${title}\"><p>Ready é</p></Cards.Card>\"\"\"\n";
    let modules = graph(root, &child, None, &[]);
    with_row(&modules, |routes, imports, store, extra| {
        let stored = store.metadata_bytes();
        let linked = LinkedRow::new(routes, imports, extra).unwrap();
        assert_eq!(linked.module().functions.len(), 1);
        let Statement::Return(expression) = &linked.module().functions[0].statements[0] else {
            panic!("page return")
        };
        let ExprKind::Deferred(literal) = &expression.kind else {
            panic!("captured JSX")
        };
        let source = routes.plan().sources()[0].source;
        assert!(std::ptr::eq(
            source.slice(literal.origin.span()).unwrap(),
            literal.origin.text()
        ));
        let component = literal
            .bindings
            .iter()
            .find(|(written, _, _)| written == "$component:Cards.card")
            .unwrap();
        let key = linked
            .calls()
            .linked_symbols
            .as_ref()
            .unwrap()
            .key(&component.1)
            .unwrap();
        assert_eq!(key.name, ["card"]);
        assert!(imports.headers(&key.module).is_some());
        assert!(
            literal
                .bindings
                .iter()
                .any(|(written, resolved, _)| written == "title" && resolved == "title")
        );
        gate(routes, imports, &linked, extra);
        assert_eq!(store.metadata_bytes(), stored);
    });
}

#[test]
fn narrative_bindings_and_written_vocabulary_remain_source_local() {
    let root = format!(
        "domain App\nimport Library.Child as Lib\n{}",
        include_str!("../../../../../../../../examples/native/narrative-team.rava")
    );
    let modules = graph(&root, CHILD, None, &[]);
    with_row(&modules, |routes, imports, _, extra| {
        let linked = LinkedRow::new(routes, imports, extra).unwrap();
        assert_eq!(linked.module().nouns.len(), 1);
        assert_eq!(linked.module().nouns[0].name, "team");
        assert_eq!(linked.module().members.len(), 1);
        assert_eq!(linked.module().members[0].name, "administrators");
        assert_eq!(
            linked.module().members[0].selector.name(),
            spelling(&linked, SymbolKind::Function, "administrator ids")
        );
        let acceptable = linked
            .module()
            .functions
            .iter()
            .find(|function| function.name == spelling(&linked, SymbolKind::Function, "acceptable"))
            .unwrap();
        let Statement::Return(expression) = &acceptable.statements[0] else {
            panic!("narrative return")
        };
        assert!(
            matches!(&expression.kind, ExprKind::Narrative(value) if matches!(value.as_ref(), rava_syntax::NarrativeExpr::Check { rule, .. } if rule == spelling(&linked, SymbolKind::Rule, "valid team")))
        );
        let query = linked
            .module()
            .functions
            .iter()
            .find(|function| {
                function.name == spelling(&linked, SymbolKind::Function, "administrator ids")
            })
            .unwrap();
        let Statement::Let { value, .. } = &query.statements[0] else {
            panic!("query binding")
        };
        assert!(
            matches!(&value.kind, ExprKind::Narrative(value) if matches!(value.as_ref(), rava_syntax::NarrativeExpr::Query(query) if query.binding.0 == "member" && query.stages.len() == 2))
        );
        gate(routes, imports, &linked, extra);
    });
}

#[test]
fn ambiguous_implicit_cases_keep_the_shared_constructor_diagnostic() {
    let root = "domain App\ntype First is either\n  Ready\n  or Missing\ntype Second is either\n  Ready\n  or Missing\ndef make() ret First =\n  return Ready\n";
    let modules = graph(root, CHILD, None, &[]);
    with_row(&modules, |routes, imports, store, extra| {
        let stored = store.metadata_bytes();
        let error = LinkedRow::new(routes, imports, extra).err().unwrap();
        assert_eq!(error.code, "E_AMBIGUOUS_CONSTRUCTOR");
        assert_eq!(
            error.explanation.as_ref().unwrap().reason,
            Reason::AmbiguousConstructor
        );
        validate(&error, &modules);
        assert_eq!(store.metadata_bytes(), stored);
    });
}
