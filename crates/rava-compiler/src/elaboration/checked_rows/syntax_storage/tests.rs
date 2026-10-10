use super::*;
use rava_source::{SourceFragment, SourceLimit, SourceSnapshot, SourceStore};
use std::{mem::size_of, sync::Arc};

fn source(text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add("retained.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn sized(text: &str, capacity: usize) -> String {
    let mut result = String::with_capacity(capacity);
    result.push_str(text);
    result
}

#[test]
fn spare_capacity_and_box_allocations_are_retained_at_the_exact_boundary() {
    let source = source("amount");
    let span = source.span(0..source.text().len()).unwrap();
    let name = sized("amount", 91);
    let literal = sized("7", 173);
    let nominal = sized("Amount", 127);
    let expected_text = name.capacity() + literal.capacity() + nominal.capacity();
    let mut constants = Vec::with_capacity(13);
    constants.push(ast::Statement::Let {
        name,
        span,
        annotation: Some(ast::Type::Named(Box::new(ast::NamedType {
            name: nominal,
            span,
        }))),
        value: ast::Expr::new(ast::ExprKind::Integer(literal), span),
    });
    let mut empty = RetainedSize::new(1 << 20, span, &|_| false);
    add_module(&ast::Module::default(), &mut empty).unwrap();
    let expected = empty.bytes()
        + constants.capacity() * size_of::<ast::Statement>()
        + size_of::<ast::NamedType>()
        + expected_text;
    let module = ast::Module {
        constants,
        ..ast::Module::default()
    };
    let mut size = RetainedSize::new(1 << 25, span, &|_| false);
    add_module(&module, &mut size).unwrap();
    assert_eq!(size.bytes(), expected);
    let mut exact = RetainedSize::new(size.peak_bytes(), span, &|_| false);
    add_module(&module, &mut exact).unwrap();
    let mut short = RetainedSize::new(size.peak_bytes() - 1, span, &|_| false);
    assert_eq!(add_module(&module, &mut short).unwrap_err().code, "E_LIMIT");
}

#[test]
fn nested_function_types_retain_effects_labels_and_unused_vector_capacity() {
    let source = source("callback");
    let span = source.span(0..8).unwrap();
    let label = sized("from", 67);
    let nominal = sized("Record", 83);
    let effect = sized("Network", 47);
    let mut parameters = Vec::with_capacity(7);
    let expected_text = label.capacity() + nominal.capacity() + effect.capacity();
    parameters.push((
        label,
        ast::Type::Named(Box::new(ast::NamedType {
            name: nominal,
            span,
        })),
    ));
    let effects = vec![effect];
    let parameter_spans = Vec::with_capacity(5);
    let effect_spans = vec![span];
    let expected = size_of::<ast::FunctionType>()
        + size_of::<ast::NamedType>()
        + parameters.capacity() * size_of::<(String, ast::Type)>()
        + effects.capacity() * size_of::<String>()
        + (parameter_spans.capacity() + effect_spans.capacity()) * size_of::<rava_source::Span>()
        + expected_text;
    let ty = ast::Type::Function(Box::new(ast::FunctionType {
        parameters,
        parameter_spans,
        result: ast::Type::Int,
        effects,
        effect_spans,
        effects_span: Some(span),
        span,
    }));
    let mut size = RetainedSize::new(1 << 25, span, &|_| false);
    add_type(&ty, &mut size).unwrap();
    assert_eq!(size.bytes(), expected);
    let mut exact = RetainedSize::new(size.peak_bytes(), span, &|_| false);
    add_type(&ty, &mut exact).unwrap();
    let mut short = RetainedSize::new(size.peak_bytes() - 1, span, &|_| false);
    assert!(add_type(&ty, &mut short).is_err());
}

#[test]
fn every_deferred_origin_is_validated_before_shared_source_storage_is_excluded() {
    let source = source("source-owned embedded literal");
    let span = source.span(0..source.text().len()).unwrap();
    let literal = ast::DeferredLiteral {
        origin: source.fragment(span).unwrap(),
        bindings: vec![("local".into(), "bound".into(), span)],
        milestone: 7,
        kind: "json".into(),
        value: "{}".into(),
    };
    let expression = ast::Expr::new(ast::ExprKind::Deferred(Box::new(literal.clone())), span);
    let missing = ast::Expr::new(
        ast::ExprKind::Missing(Box::new(ast::MissingExpr {
            hole: 0,
            role: "operand".into(),
            anchor: span,
            related_tokens: vec![ast::Token {
                kind: ast::Kind::Deferred(Box::new(literal.clone())),
                span,
            }],
        })),
        span,
    );
    let module = ast::Module {
        constants: vec![
            ast::Statement::Return(expression),
            ast::Statement::Return(missing),
        ],
        tokens: vec![ast::Token {
            kind: ast::Kind::Deferred(Box::new(literal)),
            span,
        }],
        ..ast::Module::default()
    };
    let visits = std::cell::Cell::new(0);
    let valid = |fragment: &SourceFragment| {
        visits.set(visits.get() + 1);
        fragment.span() == span && fragment.text().as_ptr() == source.text().as_ptr()
    };
    let mut size = RetainedSize::new(1 << 20, span, &valid);
    add_module(&module, &mut size).unwrap();
    assert_eq!(visits.get(), 3);
    let mut refused = RetainedSize::new(1 << 20, span, &|_| false);
    assert!(add_module(&module, &mut refused).is_err());
}

#[test]
fn parsed_narrative_and_declaration_storage_keeps_an_exact_repeatable_receipt() {
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut directories = vec![examples];
    let mut paths = Vec::new();
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            let path = entry.path();
            if kind.is_dir() {
                directories.push(path);
            } else if kind.is_file()
                && path
                    .extension()
                    .is_some_and(|extension| extension == "rava")
            {
                paths.push(path);
            }
        }
    }
    paths.sort();
    let mut measured = 0;
    for path in paths {
        let text = std::fs::read_to_string(&path).unwrap();
        let source = SourceStore::default()
            .add(
                path.to_string_lossy().into_owned(),
                text.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let module =
            ast::parse(&source).unwrap_or_else(|errors| panic!("{}: {errors:?}", path.display()));
        let span = source.span(0..source.text().len()).unwrap();
        let valid = |fragment: &SourceFragment| {
            let range = fragment.span().range();
            source
                .span(range.clone())
                .is_ok_and(|expected| expected == fragment.span())
                && source.text()[range].as_ptr() == fragment.text().as_ptr()
        };
        let mut size = RetainedSize::new(1 << 25, span, &valid);
        add_module(&module, &mut size).unwrap();
        let mut exact = RetainedSize::new(size.peak_bytes(), span, &valid);
        add_module(&module, &mut exact).unwrap();
        assert_eq!(exact.bytes(), size.bytes());
        if size.bytes() > 0 {
            let mut short = RetainedSize::new(size.peak_bytes() - 1, span, &valid);
            assert!(add_module(&module, &mut short).is_err());
        }
        measured += 1;
    }
    assert!(
        measured >= 20,
        "only {measured} maintained syntax trees measured"
    );
}

#[test]
fn recursive_walk_is_bounded_and_preserves_accepted_type_depth() {
    let source = source("Int");
    let span = source.span(0..3).unwrap();
    let mut ty = ast::Type::Int;
    for _ in 0..128 {
        ty = ast::Type::Applied(Box::new(ast::TypeApplication {
            name: "List".into(),
            arguments: vec![ty],
            span,
        }));
    }
    let mut size = RetainedSize::new(1 << 25, span, &|_| false);
    add_type(&ty, &mut size).unwrap();
    for _ in 128..600 {
        ty = ast::Type::Applied(Box::new(ast::TypeApplication {
            name: "List".into(),
            arguments: vec![ty],
            span,
        }));
    }
    let mut size = RetainedSize::new(1 << 25, span, &|_| false);
    assert_eq!(add_type(&ty, &mut size).unwrap_err().code, "E_LIMIT");
}

#[test]
fn expression_and_statement_walks_use_bounded_heap_work() {
    let source = source("nested");
    let span = source.span(0..6).unwrap();
    let mut expression = ast::Expr::new(ast::ExprKind::Unit, span);
    for _ in 0..511 {
        expression = ast::Expr::new(ast::ExprKind::Propagate(Box::new(expression)), span);
    }
    let mut size = RetainedSize::new(1 << 25, span, &|_| false);
    add_expr(&expression, &mut size).unwrap();
    expression = ast::Expr::new(ast::ExprKind::Propagate(Box::new(expression)), span);
    let error = add_expr(&expression, &mut size).unwrap_err();
    assert_eq!(error.code, "E_LIMIT");
    error.explanation.as_ref().unwrap().validate().unwrap();
    add_expr(&ast::Expr::new(ast::ExprKind::Unit, span), &mut size).unwrap();

    let mut body = vec![ast::Statement::Return(ast::Expr::new(
        ast::ExprKind::Unit,
        span,
    ))];
    for _ in 0..127 {
        body = vec![ast::Statement::ForEach(Box::new(ast::ForEach {
            item: ("item".into(), span),
            index: None,
            input: ast::Expr::new(ast::ExprKind::Unit, span),
            statements: body,
            span,
        }))];
    }
    let mut module = ast::Module {
        constants: body,
        ..ast::Module::default()
    };
    let mut size = RetainedSize::new(1 << 25, span, &|_| false);
    add_module(&module, &mut size).unwrap();
    for _ in 127..600 {
        module.constants = vec![ast::Statement::ForEach(Box::new(ast::ForEach {
            item: ("item".into(), span),
            index: None,
            input: ast::Expr::new(ast::ExprKind::Unit, span),
            statements: module.constants,
            span,
        }))];
    }
    assert_eq!(add_module(&module, &mut size).unwrap_err().code, "E_LIMIT");
}
