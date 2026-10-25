use super::*;
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};

#[derive(Default)]
struct Cursor {
    work: usize,
    peak: usize,
}
impl Cursor {
    fn session(&mut self) -> Session<'_> {
        Session {
            work: &mut self.work,
            peak: &mut self.peak,
        }
    }
}

fn source() -> SourceSnapshot {
    SourceStore::default()
        .add(
            "routes-ação.rava",
            concat!(
                "# pré😸\r\n",
                "type Routes has\r\n  first of Int\r\n  and second of Int\r\n",
                "def main(initial of Routes) ret Int =\r\n",
                "  return repeat with state be initial\r\n",
                "    when 0\r\n      is 1 then\r\n",
                "        next with Routes {first:state.first,second:state.second}\r\n",
                "      otherwise\r\n        finish with state.first\r\n",
            )
            .as_bytes(),
            SourceLimit::default(),
        )
        .unwrap()
        .as_ref()
        .clone()
}

fn inventory(arena: &TransferScratch<'_, '_>) -> (usize, usize, usize, usize, usize) {
    (
        arena.metadata_bytes(),
        arena.slots.len(),
        arena.slots.capacity(),
        arena.free.len(),
        arena.free.capacity(),
    )
}

fn fixture(
    source: &SourceSnapshot,
    operation: impl FnOnce(
        &mut TransferScratch<'static, 'static>,
        &mut Cursor,
        &mut AdmittedTask<RoutingHead<'_, '_>>,
        ScratchId,
        usize,
        Span,
    ),
) {
    let module = ast::parse(source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    checker.check_source_bodies().unwrap();
    assert!(checker.diagnostics.is_empty());
    let at = source.span(0..1).unwrap();
    let function =
        TaskFunction::new(CheckedRowView::new(&checker), checker.names["main"], at).unwrap();
    let Statement::Return(expression) = &function.body().body[0] else {
        panic!("checked Repeat fixture")
    };
    let at = expression.span;
    let selected = Value {
        fields: BTreeMap::from([(
            "kept-λ".into(),
            Value {
                local: true,
                ..Value::default()
            },
        )]),
        ..Value::default()
    };
    let head = Value {
        fields: BTreeMap::from([
            ("first".into(), selected.clone()),
            (
                "second".into(),
                Value {
                    local: true,
                    ..Value::default()
                },
            ),
        ]),
        ..Value::default()
    };
    let mut previous = selected.clone();
    previous.local = true;
    assert!(previous != selected);
    let mut joined = previous.clone();
    joined.join(selected);
    assert!(joined == previous);

    let retained = 32_768;
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(retained, at).unwrap();
    let initial = arena
        .insert_value(&head, retained, at, &mut cursor.session())
        .unwrap();
    let order = cursor
        .session()
        .record_routing(expression, 2, &head, retained + arena.metadata_bytes(), at)
        .unwrap();
    let external = retained + order.metadata_bytes();
    let mut working = arena
        .begin_record_routes(
            initial,
            order.value().as_ref().unwrap(),
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap();
    let external = external + working.metadata_bytes();
    // Only this private test can install an independently published superset
    // before a round. The public monotone capsule exposes no mutation seam.
    let finished = arena
        .insert_value(&previous, external, at, &mut cursor.session())
        .unwrap();
    working.value.finished = Some(finished);
    operation(&mut arena, &mut cursor, &mut working, initial, external, at);
}

#[test]
fn discarded_subset_finish_admits_teardown_and_preserves_published_owners() {
    let source = source();
    let mut cost = 0;
    fixture(&source, |arena, cursor, working, _, external, at| {
        let before = inventory(arena);
        let work = cursor.work;
        assert!(
            !arena
                .route_record_round(working, external, &mut cursor.session())
                .unwrap()
        );
        cost = cursor.work - work;
        assert_eq!(inventory(arena), before);
        assert!(
            arena
                .value(working.value.finished.unwrap(), at)
                .unwrap()
                .local
        );
    });
    assert!(cost > 23 && cost < MAX_WORK);

    // In this identity fixture the last authored outcome is Finish. After its
    // candidate teardown, the terminal arm advance costs two and the unchanged
    // two-field publication control costs twenty-one. Target that teardown's
    // one-step-short boundary as well as the complete operation boundary.
    for remaining in [cost, cost - 1, cost - 23 - 1] {
        fixture(&source, |arena, cursor, working, initial, external, at| {
            let before = inventory(arena);
            let head_id = working.value.value;
            let finished_id = working.value.finished.unwrap();
            let old_head = arena.value(head_id, at).unwrap().clone();
            let old_finish = arena.value(finished_id, at).unwrap().clone();
            let old_initial = arena.value(initial, at).unwrap().clone();
            let pointers = (
                arena
                    .value(head_id, at)
                    .unwrap()
                    .fields
                    .get_key_value("first")
                    .unwrap()
                    .0
                    .as_ptr(),
                arena
                    .value(finished_id, at)
                    .unwrap()
                    .fields
                    .get_key_value("kept-λ")
                    .unwrap()
                    .0
                    .as_ptr(),
            );
            cursor.work = MAX_WORK - remaining;
            let starting = cursor.work;
            let result = arena.route_record_round(working, external, &mut cursor.session());
            if remaining == cost {
                assert!(!result.unwrap());
                assert_eq!(cursor.work, MAX_WORK);
            } else {
                let error = result.unwrap_err();
                assert_eq!(error.code, "E_LIMIT");
                assert_eq!(error.rule, Some("R058"));
                assert_eq!(error.labels[0].span, at);
                error.explanation.as_ref().unwrap().validate().unwrap();
                assert!(
                    error
                        .labels
                        .iter()
                        .all(|label| source.slice(label.span).is_ok())
                );
                assert_eq!(cursor.work, MAX_WORK + 1);
            }
            assert!(cursor.work > starting);
            assert_eq!(inventory(arena), before);
            assert!(working.value.value == head_id);
            assert!(working.value.finished == Some(finished_id));
            assert!(arena.value(head_id, at).unwrap() == &old_head);
            assert!(arena.value(finished_id, at).unwrap() == &old_finish);
            assert!(arena.value(initial, at).unwrap() == &old_initial);
            assert_eq!(
                pointers.0,
                arena
                    .value(head_id, at)
                    .unwrap()
                    .fields
                    .get_key_value("first")
                    .unwrap()
                    .0
                    .as_ptr()
            );
            assert_eq!(
                pointers.1,
                arena
                    .value(finished_id, at)
                    .unwrap()
                    .fields
                    .get_key_value("kept-λ")
                    .unwrap()
                    .0
                    .as_ptr()
            );
        });
    }
}
