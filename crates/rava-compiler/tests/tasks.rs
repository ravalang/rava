mod support;
use rava_source::{SourceLimit, SourceStore};
const EFFECTS: &str = "FileRead,FileWrite,Network,Clock,Random,Console,State,Task";
fn compile(source: &str) -> Result<rava_core::VerifiedProgram, Vec<rava_source::Diagnostic>> {
    let s = SourceStore::default()
        .add(
            "task-boundary.rava",
            source.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    rava_compiler::compile(&s)
}
fn main(body: &str) -> String {
    format!(
        "def main(using workers of TaskAuthority, state state of State) ret Bool requires [{EFFECTS}] =\n{}\n",
        body.lines()
            .map(|s| format!("  {s}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
}
fn execute(jobs: &str) -> String {
    format!(
        "return when call run tasks(in: {jobs}, maximum: 1, using: workers)\n  is perfect with values then\n    yield true\n  is imperfect with issue then\n    yield false"
    )
}
#[test]
fn cell_capture_cannot_cross_the_boundary() {
    let base = "let cell be call new cell(value: 42, using: state)\nlet work be function() ret Outcome of Int because String requires [State] =\n  return perfect with call read cell(from: cell)\n";
    for jobs in ["[work]", "jobs"] {
        let mut body = base.to_owned();
        if jobs == "jobs" {
            body.push_str("let jobs be [work]\n");
        }
        body.push_str(&execute(jobs));
        let errors = compile(&main(&body)).unwrap_err();
        assert_eq!(errors[0].code, "E_RESOURCE", "{errors:?}");
        assert_eq!(errors[0].rule, Some("R058"));
    }
}
#[test]
fn capture_through_another_closure_is_rejected() {
    let body = "let cell be call new cell(value: 42, using: state)\nlet reader be function() ret Int requires [State] =\n  return call read cell(from: cell)\nlet work be function() ret Outcome of Int because String requires [State] =\n  return perfect with call reader()\n";
    assert_eq!(
        compile(&main(&(body.to_owned() + &execute("[work]")))).unwrap_err()[0].code,
        "E_RESOURCE"
    );
}
#[test]
fn generic_identity_retains_capture_provenance() {
    let prefix = "def identity with any T(value of T) ret T =\n  return value\n";
    let body = "let cell be call new cell(value: 42, using: state)\nlet work be function() ret Outcome of Int because String requires [State] =\n  return perfect with call read cell(from: cell)\nlet carried be call identity(value: work)\n";
    assert_eq!(
        compile(&(prefix.to_owned() + &main(&(body.to_owned() + &execute("[carried]")))))
            .unwrap_err()[0]
            .code,
        "E_RESOURCE"
    );
}
#[test]
fn unused_resource_closure_does_not_poison_safe_callable_type() {
    let body = "let cell be call new cell(value: 42, using: state)\nlet unused be function() ret Outcome of Int because String requires [State] =\n  return perfect with call read cell(from: cell)\nlet work be function() ret Outcome of Int because String requires [State] =\n  return perfect with 7\n";
    compile(&main(&(body.to_owned() + &execute("[work]")))).unwrap();
}
#[test]
fn worker_created_cell_can_produce_a_plain_result() {
    let body = "let work be function() ret Outcome of Int because String requires [State] =\n  let cell be call new cell(value: 42, using: state)\n  return perfect with call read cell(from: cell)\n";
    compile(&main(&(body.to_owned() + &execute("[work]")))).unwrap();
}
#[test]
fn worker_created_cell_cannot_be_returned() {
    let body = "let work be function() ret Outcome of (Cell of (Int)) because String requires [State] =\n  return perfect with call new cell(value: 42, using: state)\n";
    let errors = compile(&main(&(body.to_owned() + &execute("[work]")))).unwrap_err();
    assert_eq!(errors[0].code, "E_RESOURCE");
    let evidence = errors[0].explanation.as_ref().unwrap();
    evidence.validate().unwrap();
    assert_eq!(evidence.reason, rava_source::diagnostic::Reason::TaskResult);
    assert!(evidence.facts.iter().any(|f| matches!(&f.value,
        rava_source::diagnostic::FactValue::ActualType(ty) if ty == "Outcome of (Cell of (Int)) because String")));
    assert!(evidence.facts.iter().any(|f| matches!(&f.value,
        rava_source::diagnostic::FactValue::Signature { name, .. } if name == "task callback")));
}
#[test]
fn worker_result_closure_cannot_hide_a_cell() {
    let body = "let work be function() ret Outcome of (Function () ret (Int) requires [State]) because String requires [State] =\n  let cell be call new cell(value: 42, using: state)\n  let hidden be function() ret Int requires [State] =\n    return call read cell(from: cell)\n  return perfect with hidden\n";
    assert_eq!(
        compile(&main(&(body.to_owned() + &execute("[work]")))).unwrap_err()[0].code,
        "E_RESOURCE"
    );
}
#[test]
fn closure_record_projection_keeps_field_provenance() {
    let prefix = "type Holder has\n  safe of Function () ret (Outcome of Int because String) requires [State]\n  and local of Function () ret (Outcome of Int because String) requires [State]\n";
    let body = "let cell be call new cell(value: 42, using: state)\nlet local be function() ret Outcome of Int because String requires [State] =\n  return perfect with call read cell(from: cell)\nlet safe be function() ret Outcome of Int because String requires [State] =\n  return perfect with 42\nlet holder be Holder { safe: safe, local: local }\n";
    compile(&(prefix.to_owned() + &main(&(body.to_owned() + &execute("[holder.safe]"))))).unwrap();
    assert_eq!(
        compile(&(prefix.to_owned() + &main(&(body.to_owned() + &execute("[holder.local]")))))
            .unwrap_err()[0]
            .code,
        "E_RESOURCE"
    );
}
#[test]
fn task_effects_and_callable_signatures_are_checked() {
    let base = main(
        &("let work be function() ret Outcome of Int because String =\n  return perfect with 42\n"
            .to_owned()
            + &execute("[work]")),
    );
    for invalid in [
        base.replace(&format!("requires [{EFFECTS}]"), "requires [Task]"),
        base.replace(
            "function() ret Outcome",
            "function(value of Int) ret Outcome",
        ),
        base.replace("maximum: 1", "maximum: \"one\""),
    ] {
        assert!(compile(&invalid).is_err());
    }
    compile(&base).unwrap();
}
#[test]
fn bound_pure_callable_lists_widen_effects_without_invocation() {
    compile(&main(&("let work be function() ret Outcome of Int because String =\n  return perfect with 42\nlet jobs be [work,work]\n".to_owned()+&execute("jobs")))).unwrap();
}

#[test]
fn core_rejects_malformed_task_dispatch_and_report_types() {
    let p = compile(&main(
        &("let work be function() ret Outcome of Int because String =\n  return perfect with 42\n"
            .to_owned()
            + &execute("[work]")),
    ))
    .unwrap();
    let location = p
        .functions()
        .iter()
        .enumerate()
        .find_map(|(fi, f)| {
            f.blocks.iter().enumerate().find_map(|(bi, b)| {
                b.instructions.iter().enumerate().find_map(|(ii, i)| {
                    matches!(i.operation, rava_core::Operation::Tasks { .. })
                        .then_some((fi, bi, ii))
                })
            })
        })
        .unwrap();
    for mutation in 0..6 {
        let mut functions = p.functions().to_vec();
        let (fi, bi, ii) = location;
        let instruction = &mut functions[fi].blocks[bi].instructions[ii];
        let rava_core::Operation::Tasks {
            function,
            arguments,
            until_imperfect,
        } = &mut instruction.operation
        else {
            unreachable!()
        };
        match mutation {
            0 => {
                arguments.pop();
            }
            1 => *function = rava_core::FunctionId(usize::MAX),
            2 => *until_imperfect = true,
            3 => arguments[1] = arguments[0],
            4 => arguments[2] = arguments[1],
            _ => functions[fi].effects = 128,
        }
        assert!(
            support::reverify(
                &p,
                functions,
                p.records().to_vec(),
                p.variants().to_vec(),
                p.metadata().to_vec()
            )
            .is_err(),
            "mutation {mutation}"
        );
    }
}
#[test]
fn local_stream_can_be_closed_and_its_close_outcome_returned() {
    let body = r#"let work be function() ret Outcome of Unit because CloseIssue requires [FileRead,State] =
  let stream be when call open stream(using: SourceAdapter { items: [1,2] })
    is perfect with value then
      yield value
    is imperfect with issue then
      return imperfect with CloseIssue.Failed
  return call close stream(stream: stream)
"#;
    compile(&main(&(body.to_owned() + &execute("[work]")))).unwrap();
}
#[test]
fn resource_capture_diagnostic_uses_original_line_endings() {
    let source=main(&("let cell be call new cell(value:42,using:state)\nlet work be function() ret Outcome of Int because String requires [State] =\n  return perfect with call read cell(from:cell)\n".to_owned()+&execute("[work]")));
    for separator in ["\n", "\r\n", "\r"] {
        let text = source.replace('\n', separator);
        let store = SourceStore::default()
            .add("ação.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let errors = rava_compiler::compile(&store).unwrap_err();
        assert_eq!(errors[0].code, "E_RESOURCE");
        assert_eq!(store.slice(errors[0].labels[0].span).unwrap(), "[work]");
    }
}
