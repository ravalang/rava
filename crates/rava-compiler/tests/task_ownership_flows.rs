use rava_source::{SourceLimit, SourceStore};
const EFFECTS: &str = "FileRead,FileWrite,Network,Clock,Random,Console,State,Task";
const TYPES: &str = "alias JobResult to Outcome of Int because String\nalias Job to Function () ret (JobResult) requires [State]\n";
const SETUP: &str = "let payload be call new cell(value:42, using:state)\nlet safe be function() ret JobResult requires [State] =\n  return perfect with 7\nlet local be function() ret JobResult requires [State] =\n  return perfect with call read cell(from:payload)\n";
fn source(prefix: &str, body: &str) -> String {
    format!(
        "{TYPES}{prefix}\ndef main(using workers of TaskAuthority, state state of State) ret Bool requires [{EFFECTS}] =\n{}\n",
        body.lines()
            .map(|line| format!("  {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
}
fn submit(value: &str) -> String {
    format!(
        "return when call run tasks(in:[{value}], maximum:1, using:workers)\n  is perfect with values then\n    yield true\n  is imperfect with issue then\n    yield false"
    )
}
fn check(text: &str, reject: bool) {
    let file = SourceStore::default()
        .add(
            "ownership-flow.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let result = rava_compiler::compile(&file);
    if reject {
        let errors = result
            .err()
            .unwrap_or_else(|| panic!("task-local closure must be rejected statically"));
        assert_eq!(errors[0].code, "E_RESOURCE", "{errors:?}\n{text}");
        assert_eq!(errors[0].rule, Some("R058"));
    } else {
        result.unwrap_or_else(|errors| panic!("{errors:?}\n{text}"));
    }
}
#[test]
fn saved_review_regressions_are_compile_errors() {
    for text in [
        include_str!("fixtures/tasks/loop-transfer.rava"),
        include_str!("fixtures/tasks/cell-write-transfer.rava"),
    ] {
        check(text, true);
    }
}
#[test]
fn repeat_capture_flow_reaches_a_fixed_point() {
    for width in [3, 5, 9, 17] {
        let fields = (0..width)
            .map(|i| format!("  {}slot{i} of Job\n", if i == 0 { "" } else { "and " }))
            .collect::<String>();
        let initial = (0..width)
            .map(|i| format!("slot{i}:{}", if i == width - 1 { "local" } else { "safe" }))
            .collect::<Vec<_>>()
            .join(",");
        let next = (0..width)
            .map(|i| format!("slot{i}:state.slot{}", (i + 1).min(width - 1)))
            .collect::<Vec<_>>()
            .join(",");
        let prefix = format!("type Rotating has\n{fields}  and step of Int\n");
        let body = format!(
            "{SETUP}let selected be repeat with state be Rotating {{{initial},step:0}}\n  when state.step\n    is {} then\n      finish with state.slot0\n    otherwise\n      next with Rotating {{{next},step:state.step+1}}\n{}",
            width - 1,
            submit("selected")
        );
        check(&source(&prefix, &body), true);
    }
}

#[test]
fn repeated_field_routes_keep_safe_jobs_independent_of_outer_captures() {
    let prefix = "type Jobs has\n  first of Job\n  and second of Job\n  and step of Int\n";
    for branches in [
        "is 1 then\n  finish with state.first\notherwise\n  next with Jobs {first:state.second,second:state.second,step:state.step+1}",
        "is 0 then\n  next with Jobs {first:state.second,second:state.second,step:state.step+1}\notherwise\n  finish with state.first",
    ] {
        let branches = branches
            .lines()
            .map(|line| format!("    {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let body = format!(
            "{SETUP}let selected be repeat with state be Jobs {{first:safe,second:safe,step:0}}\n  when state.step\n{branches}\n{}",
            submit("selected")
        );
        check(&source(prefix, &body), false);
    }
}

#[test]
fn finish_restores_outer_bindings_and_retains_cell_effects_and_escaping_captures() {
    for selected in ["observed", "escaped"] {
        let body = format!(
            "{SETUP}let holder be call new cell(value:safe,using:state)\nlet outer be payload\nlet escaped be repeat with step be 0\n  let captured be payload\n  perform call write cell(to:holder,value:local)\n  let work be function() ret JobResult requires [State] =\n    return perfect with call read cell(from:captured)\n  finish with work\nlet observed be call read cell(from:holder)\nperform call write cell(to:outer,value:42)\n{}",
            submit(selected)
        );
        let text = source("", &body);
        let file = SourceStore::default()
            .add(
                "finish-ownership-flow.rava",
                text.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let errors = rava_compiler::compile(&file)
            .err()
            .unwrap_or_else(|| panic!("Finish must retain {selected}'s local ownership facts"));
        assert_eq!(errors[0].code, "E_RESOURCE", "{errors:?}\n{text}");
        assert_eq!(errors[0].rule, Some("R058"));
        assert_eq!(
            file.slice(errors[0].labels[0].span).unwrap(),
            format!("[{selected}]")
        );
        errors[0].explanation.as_ref().unwrap().validate().unwrap();
    }
}

#[test]
fn writes_follow_direct_and_projected_aliases() {
    for (prefix, alias) in [
        ("", "let alias be holder\n"),
        (
            "type Holder has\n  slot of Cell of (Job)\n",
            "let record be Holder {slot:holder}\nlet alias be record.slot\n",
        ),
    ] {
        check(
            &source(
                prefix,
                &format!(
                    "{SETUP}let holder be call new cell(value:safe,using:state)\n{alias}perform call write cell(to:alias,value:local)\nlet selected be call read cell(from:holder)\n{}",
                    submit("selected")
                ),
            ),
            true,
        );
    }
}
#[test]
fn writes_in_helper_calls_update_caller_cells() {
    let prefix = "def replace(in target of Cell of (Job), with value of Job) ret Unit requires [State] =\n  return call write cell(to:target,value:value)\n";
    check(
        &source(
            prefix,
            &format!(
                "{SETUP}let holder be call new cell(value:safe,using:state)\nperform call replace(in:holder,with:local)\nlet selected be call read cell(from:holder)\n{}",
                submit("selected")
            ),
        ),
        true,
    );
}
#[test]
fn cell_argument_order_uses_labels() {
    check(
        &source(
            "",
            &format!(
                "{SETUP}let holder be call new cell(using:state,value:local)\nlet selected be call read cell(from:holder)\n{}",
                submit("selected")
            ),
        ),
        true,
    );
    check(
        &source(
            "",
            &format!(
                "{SETUP}let holder be call new cell(value:safe,using:state)\nperform call write cell(value:local,to:holder)\nlet selected be call read cell(from:holder)\n{}",
                submit("selected")
            ),
        ),
        true,
    );
}
#[test]
fn definite_safe_replacement_and_old_snapshot_remain_transferable() {
    check(
        &source(
            "",
            &format!(
                "{SETUP}let holder be call new cell(value:local,using:state)\nperform call write cell(to:holder,value:safe)\nlet selected be call read cell(from:holder)\n{}",
                submit("selected")
            ),
        ),
        false,
    );
    check(
        &source(
            "",
            &format!(
                "{SETUP}let holder be call new cell(value:safe,using:state)\nlet selected be call read cell(from:holder)\nperform call write cell(to:holder,value:local)\n{}",
                submit("selected")
            ),
        ),
        false,
    );
}
#[test]
fn separate_factory_calls_keep_distinct_cell_identities() {
    let prefix = "def holder(value of Job, using state of State) ret Cell of (Job) requires [State] =\n  return call new cell(value:value,using:state)\n";
    check(
        &source(
            prefix,
            &format!(
                "{SETUP}let first be call holder(value:safe,using:state)\nlet second be call holder(value:safe,using:state)\nperform call write cell(to:first,value:local)\nlet selected be call read cell(from:second)\n{}",
                submit("selected")
            ),
        ),
        false,
    );
}
#[test]
fn branch_stores_join_possible_writes() {
    let body = format!(
        "{SETUP}let holder be call new cell(value:safe,using:state)\nwhen call read cell(from:payload)\n  is 42 then\n    perform call write cell(to:holder,value:local)\n    yield ()\n  otherwise\n    perform call write cell(to:holder,value:safe)\n    yield ()\nlet selected be call read cell(from:holder)\n{}",
        submit("selected")
    );
    check(&source("", &body), true);
}
#[test]
fn repeat_fixed_point_includes_mutable_contents() {
    let body = format!(
        "{SETUP}let first be call new cell(value:safe,using:state)\nlet second be call new cell(value:safe,using:state)\nlet third be call new cell(value:local,using:state)\nlet selected be repeat with state be 0\n  when state\n    is 3 then\n      finish with call read cell(from:first)\n    otherwise\n      perform call write cell(to:first,value:call read cell(from:second))\n      perform call write cell(to:second,value:call read cell(from:third))\n      next with state+1\n{}",
        submit("selected")
    );
    check(&source("", &body), true);
}
#[test]
fn for_each_reaches_store_fixed_point() {
    let body = format!(
        "{SETUP}let first be call new cell(value:safe,using:state)\nlet second be call new cell(value:safe,using:state)\nlet third be call new cell(value:local,using:state)\nfor each step in [0,1,2]\n  perform call write cell(to:first,value:call read cell(from:second))\n  perform call write cell(to:second,value:call read cell(from:third))\nlet selected be call read cell(from:first)\n{}",
        submit("selected")
    );
    check(&source("", &body), true);
}
#[test]
fn alternative_callees_join_their_store_effects() {
    let body = format!(
        "{SETUP}let holder be call new cell(value:safe,using:state)\nlet use_local be function() ret Unit requires [State] =\n  return call write cell(to:holder,value:local)\nlet use_safe be function() ret Unit requires [State] =\n  return call write cell(to:holder,value:safe)\nlet action be when (call read cell(from:payload)) is 42 then use_local otherwise use_safe\nperform call action()\nlet selected be call read cell(from:holder)\n{}",
        submit("selected")
    );
    check(&source("", &body), true);
}
#[test]
fn ordinary_recursive_data_construction_converges() {
    let prefix = "type Chain is either\n  End\n  or More with Chain\ntype Builder has\n  chain of Chain\n  and step of Int\n";
    let body = format!(
        "let chain be repeat with state be Builder {{chain:End,step:0}}\n  when state.step\n    is 100 then\n      finish with state.chain\n    otherwise\n      next with Builder {{chain:More with state.chain,step:state.step+1}}\nlet work be function() ret Outcome of Chain because String =\n  return perfect with chain\n{}",
        submit("work")
    );
    check(&source(prefix, &body), false);
}
#[test]
fn repaired_capture_error_preserves_original_source_bytes() {
    let original = include_str!("fixtures/tasks/cell-write-transfer.rava");
    for newline in ["\n", "\r\n", "\r"] {
        let text = original.replace('\n', newline);
        let file = SourceStore::default()
            .add("ação.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let errors = rava_compiler::compile(&file).err().unwrap();
        assert_eq!(errors[0].code, "E_RESOURCE");
        assert_eq!(file.slice(errors[0].labels[0].span).unwrap(), "[selected]");
    }
}
