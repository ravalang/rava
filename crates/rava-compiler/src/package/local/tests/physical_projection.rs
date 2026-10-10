use super::{captures, identify};
use crate::{
    package::local::{PhysicalSourceId, materialize_local},
    standard::StandardContext,
};
use rava_syntax::{ExprKind, Statement};

#[test]
fn complete_call_and_function_occurrences_select_the_authored_equal_copy() {
    for (expression, alias, function) in [
        ("call First.answer()", "First", false),
        ("call  Second . answer(\r\n  )", "Second", false),
        ("call Second.`answer`()", "Second", false),
        ("function  Second . answer", "Second", true),
        ("function First.`answer`", "First", true),
    ] {
        let text = format!(
            "# café 日本語\r\ndomain Application\r\nimport Left.Library as First\r\nimport Right.Library as Second\r\ndef main() ret Int =\r\n  return {expression}\r\n"
        );
        let discovery = captures("Application", &text, 42, "'Library'");
        let graph = materialize_local(
            discovery.clone(),
            identify(&discovery),
            &StandardContext::from_root("/absent"),
        )
        .unwrap();
        let caller = discovery.nodes()[0].files()[0].source();
        let left = discovery.nodes()[1].files()[0].source();
        let right = discovery.nodes()[2].files()[0].source();
        let parsed = rava_syntax::parse(caller).unwrap();
        let Statement::Return(value) = &parsed.functions[0].statements[0] else {
            panic!("return expression")
        };
        assert_eq!(matches!(&value.kind, ExprKind::Call { .. }), !function);
        let definition = rava_syntax::parse(left).unwrap().functions[0].name_span;
        let selected = graph.project_definition(value.span, definition).unwrap();
        let target = if alias == "First" { left } else { right };
        assert_eq!(selected.file(), target.file());
        assert_eq!(selected.revision(), target.revision());
        assert_eq!(target.slice(selected).unwrap(), "answer");
        if let ExprKind::Call { name_span, .. } = &value.kind {
            assert_eq!(
                graph.project_definition(**name_span, definition),
                Some(selected)
            );
        }
        // A reference inside the equivalent original selects that original.
        let own = right.span(definition.range()).unwrap();
        assert_eq!(graph.project_definition(own, definition), Some(own));
        assert_eq!(
            graph
                .source(PhysicalSourceId::of(target))
                .unwrap()
                .snapshot()
                .slice(selected)
                .unwrap(),
            "answer"
        );
    }
}

#[test]
fn route_matching_requires_an_alias_token_and_keeps_quoted_names_local() {
    use crate::package::local::route_matches;
    assert!(route_matches(
        "call\tRight . `read value`(value: 1)",
        "Right"
    ));
    assert!(route_matches("function Right . answer", "Right"));
    assert!(!route_matches("call Righteous.answer()", "Right"));
    assert!(!route_matches("call read(value: Right.answer)", "Right"));
    assert!(!route_matches("call `Right.answer`()", "Right"));
}
