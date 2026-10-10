use super::{
    super::super::tests::{cell, nested, validate},
    *,
};
use std::mem::size_of_val;

mod copy_dimensions;

fn source_with_newline(newline: &str) -> rava_source::SourceSnapshot {
    let text = format!("# pré😸{newline}def main() ret Int ={newline}  return 42{newline}");
    rava_source::SourceStore::default()
        .add(
            "operand-ação.rava",
            text.as_bytes(),
            rava_source::SourceLimit::default(),
        )
        .unwrap()
        .as_ref()
        .clone()
}
fn source() -> rava_source::SourceSnapshot {
    source_with_newline("\r\n")
}
fn at(source: &rava_source::SourceSnapshot) -> Span {
    let start = source.text().find("def").unwrap();
    source.span(start..start + 3).unwrap()
}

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

// Independent Rust 1.96 B=6 inventory plus actual owned capacities. No
// production storage/arena receipt helper supplies these expected bytes.
fn tree<K, V>(count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let alignment = align_of::<K>()
        .max(align_of::<V>())
        .max(align_of::<usize>());
    let node = 13 * size_of::<usize>() + 4 + 11 * (size_of::<K>() + size_of::<V>()) + 6 * alignment;
    (1 + (count - 1) / 5) * node
}
fn value_backing(value: &Value<'_, '_>) -> usize {
    tree::<FormalKey, ()>(value.formals.membership.len())
        + value.formals.encounter.capacity() * size_of::<FormalGeneric<'_, '_>>()
        + tree::<CellSite, ()>(value.cells.len())
        + value
            .cells
            .iter()
            .map(|site| site.calls.capacity() * size_of::<Site>())
            .sum::<usize>()
        + tree::<String, Value<'_, '_>>(value.fields.len())
        + value
            .fields
            .iter()
            .map(|(name, value)| name.capacity() + value_backing(value))
            .sum::<usize>()
        + value.items.capacity() * size_of::<Value<'_, '_>>()
        + value.items.iter().map(value_backing).sum::<usize>()
        + value.closures.capacity() * size_of::<Closure<'_, '_>>()
        + value
            .closures
            .iter()
            .map(|closure| {
                environment_backing(&closure.captures) + generic_backing(&closure.generic_facts)
            })
            .sum::<usize>()
}
fn environment_backing(value: &Environment<'_, '_>) -> usize {
    tree::<usize, Value<'_, '_>>(value.len()) + value.values().map(value_backing).sum::<usize>()
}
fn generic_backing(value: &GenericFacts<'_, '_>) -> usize {
    value.capacity() * size_of::<Value<'_, '_>>() + value.iter().map(value_backing).sum::<usize>()
}
fn store_backing(value: &CellStore<'_, '_>) -> usize {
    tree::<CellSite, CellState<'_, '_>>(value.len())
        + value
            .iter()
            .map(|(site, state)| {
                site.calls.capacity() * size_of::<Site>() + value_backing(&state.contents)
            })
            .sum::<usize>()
}
fn measured(arena: &TransferScratch<'_, '_>) -> usize {
    size_of::<TransferScratch<'_, '_>>()
        + arena.slots.capacity() * size_of::<Slot<'_, '_>>()
        + arena.free.capacity() * size_of::<usize>()
        + arena
            .slots
            .iter()
            .filter_map(|slot| slot.owner.as_ref())
            .map(|owner| match owner.value() {
                Owner::Value(value) => value_backing(value),
                Owner::Environment(value) => environment_backing(value),
                Owner::Store(value) => store_backing(value),
                Owner::Generics(value) => generic_backing(value),
            })
            .sum::<usize>()
}
fn reference(error: &Diagnostic, source: &rava_source::SourceSnapshot) {
    assert_eq!(error.code, "E_METADATA");
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| source.slice(label.span).is_ok())
    );
}
fn budget_facts(error: &Diagnostic, maximum: usize, observed: usize) {
    use rava_source::diagnostic::FactValue;
    assert!(error.explanation.as_ref().unwrap().facts.iter().any(|fact| {
        matches!(&fact.value,
            FactValue::Budget { maximum: Some(saved_maximum), observed: Some(saved_observed), .. }
                if *saved_maximum == maximum as u64 && *saved_observed == observed as u64
        )
    }));
}

#[test]
fn strong_bind_keeps_other_locals_and_distinguishes_absent_from_present_empty() {
    let source = source();
    let at = at(&source);
    let unsafe_value = Value {
        cells: BTreeSet::from([cell(&source, 11)]),
        local: true,
        ..Value::default()
    };
    let other = Value {
        fields: BTreeMap::from([("payload-λ".into(), nested(4))]),
        ..Value::default()
    };
    let env = Environment::from([
        (4, unsafe_value.clone()),
        (11, Value::default()),
        (31, other.clone()),
    ]);
    let scalar = Value::default();
    let external = 8192
        + size_of::<Environment<'_, '_>>()
        + environment_backing(&env)
        + 3 * size_of::<Value<'_, '_>>()
        + value_backing(&unsafe_value)
        + value_backing(&other);
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let environment = arena
        .insert_environment(&env, external, at, &mut cursor.session())
        .unwrap();
    let value = arena
        .insert_value(&scalar, external, at, &mut cursor.session())
        .unwrap();
    arena
        .bind(environment, 4, value, external, at, &mut cursor.session())
        .unwrap();
    let result = arena.environment(environment, at).unwrap();
    assert_eq!(result.len(), 3);
    assert!(result[&4].empty());
    assert!(result[&11].empty());
    assert!(result[&31] == other);
    let absent_query_work = 5 + result.len();
    assert!(env[&4].contains_local());
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    let before = (
        arena.metadata_bytes(),
        arena.slots.len(),
        arena.slots.capacity(),
        arena.free.capacity(),
    );
    let work = cursor.work;
    assert!(
        arena
            .copy_binding(environment, 99, external, at, &mut cursor.session())
            .unwrap()
            .is_none()
    );
    // The three admitted keys form one leaf. A missing lookup visits at most
    // those three keys, beside the five scalar query/control steps.
    assert_eq!(cursor.work - work, absent_query_work);
    assert_eq!(
        before,
        (
            arena.metadata_bytes(),
            arena.slots.len(),
            arena.slots.capacity(),
            arena.free.capacity()
        )
    );
    let work = cursor.work;
    assert!(
        arena
            .project_binding(
                environment,
                99,
                "absent-λ",
                external,
                at,
                &mut cursor.session()
            )
            .unwrap()
            .is_none()
    );
    assert_eq!(cursor.work - work, absent_query_work);
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    for binding in [4, 11] {
        let copy = arena
            .copy_binding(environment, binding, external, at, &mut cursor.session())
            .unwrap()
            .unwrap();
        assert!(arena.value(copy, at).unwrap().empty());
        assert_eq!(arena.metadata_bytes(), measured(&arena));
    }
    let assigned = arena
        .insert_value(&unsafe_value, external, at, &mut cursor.session())
        .unwrap();
    arena
        .bind(
            environment,
            71,
            assigned,
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap();
    assert!(arena.environment(environment, at).unwrap()[&71] == unsafe_value);
    assert!(arena.environment(environment, at).unwrap()[&31] == other);
    assert!(arena.environment(environment, at).unwrap()[&4].empty());
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

#[test]
fn fields_and_elements_match_ordinary_locality_formal_order_and_closure_facts() {
    let source = rava_source::SourceStore::default()
        .add(
            "operand-ação.rava",
            b"def carry with any T, U(first of T, second of U) ret T =\r\n  return first\r\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap()
        .as_ref()
        .clone();
    let at = at(&source);
    let module = ast::parse(&source).unwrap();
    let mut first = Checker::new(&module).unwrap();
    first.check_all().unwrap();
    let mut second = Checker::new(&module).unwrap();
    second.check_all().unwrap();
    let a = TaskFunction::new(CheckedRowView::new(&first), first.names["carry"], at).unwrap();
    let b = TaskFunction::new(CheckedRowView::new(&second), second.names["carry"], at).unwrap();
    let a0 = super::super::super::formal(a, 0, 16384, at).unwrap();
    let b0 = super::super::super::formal(b, 0, 16384 + a0.metadata_bytes(), at).unwrap();
    let selected = Value {
        formals: b0.value().formals.clone(),
        cells: BTreeSet::from([cell(&source, 7)]),
        fields: BTreeMap::from([("leaf".into(), nested(2))]),
        items: vec![Value::default(), nested(3)],
        closures: vec![Closure {
            function: a,
            captures: Environment::from([(77, nested(2))]),
            generic_facts: vec![a0.value().clone(), Value::default()],
        }],
        ..Value::default()
    };
    let input = Value {
        local: true,
        formals: a0.value().formals.clone(),
        cells: BTreeSet::from([cell(&source, 99)]),
        fields: BTreeMap::from([
            ("present-λ".into(), selected.clone()),
            ("scalar".into(), Value::default()),
            ("unrelated".into(), nested(2)),
        ]),
        items: vec![
            Value::default(),
            selected.clone(),
            a0.value().clone(),
            selected.clone(),
        ],
        closures: vec![Closure {
            function: b,
            captures: Environment::new(),
            generic_facts: vec![Value::default(), b0.value().clone()],
        }],
    };
    let environment = Environment::from([(31, input.clone())]);
    let external = 1024 * 1024
        + size_of::<Value<'_, '_>>()
        + value_backing(&input)
        + size_of::<Value<'_, '_>>()
        + value_backing(&selected)
        + size_of::<Environment<'_, '_>>()
        + environment_backing(&environment)
        + a0.metadata_bytes()
        + b0.metadata_bytes();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let value = arena
        .insert_value(&input, external, at, &mut cursor.session())
        .unwrap();
    let environment = arena
        .insert_environment(&environment, external, at, &mut cursor.session())
        .unwrap();
    for name in ["present-λ", "scalar", "missing"] {
        let expected = input.field(name);
        let live = external + size_of::<Value<'_, '_>>() + value_backing(&expected);
        let result = arena
            .project(value, name, live, at, &mut cursor.session())
            .unwrap();
        let projected = arena.value(result, at).unwrap();
        assert!(projected == &expected);
        assert_eq!(projected.local, name == "missing");
        if name == "present-λ" {
            assert!(
                projected
                    .formals
                    .encounter
                    .iter()
                    .map(|atom| atom.function)
                    .eq([b, a])
            );
            assert_eq!(projected.closures[0].generic_facts.len(), 2);
            assert!(projected.closures[0].generic_facts[1].empty());
        } else {
            assert!(
                projected.fields.is_empty()
                    && projected.items.is_empty()
                    && projected.cells.is_empty()
                    && projected.closures.is_empty()
            );
        }
        let bound = arena
            .project_binding(environment, 31, name, live, at, &mut cursor.session())
            .unwrap()
            .unwrap();
        assert!(arena.value(bound, at).unwrap() == &expected);
        assert!(arena.environment(environment, at).unwrap()[&31] == input);
        assert_eq!(arena.metadata_bytes(), measured(&arena));
    }
    let expected = input.element();
    let result = arena
        .element(
            value,
            external + size_of::<Value<'_, '_>>() + value_backing(&expected),
            at,
            &mut cursor.session(),
        )
        .unwrap();
    let projected = arena.value(result, at).unwrap();
    assert!(projected == &expected);
    assert!(
        projected
            .formals
            .encounter
            .iter()
            .map(|atom| atom.function)
            .eq([a, b])
    );
    assert!(!projected.cells.contains(&cell(&source, 99)));
    assert_eq!(projected.closures.len(), 1);
    assert_eq!(projected.closures[0].generic_facts.len(), 2);
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    assert!(arena.value(value, at).unwrap() == &input);
}

const EXTERNAL: usize = 8192;
#[derive(Clone, Copy)]
enum Operation {
    Bind,
    Read,
    Project,
    ProjectBinding,
    Element,
}
struct Fixture {
    arena: TransferScratch<'static, 'static>,
    cursor: Cursor,
    environment: ScratchId,
    value: ScratchId,
}
fn fixture(source: &rava_source::SourceSnapshot) -> Fixture {
    let at = at(source);
    let value = Value {
        fields: BTreeMap::from([
            ("earlier-λ".repeat(1024), nested(2)),
            ("later-λ".into(), nested(48)),
        ]),
        items: vec![
            Value {
                fields: BTreeMap::from([("first".repeat(512), nested(1))]),
                ..Value::default()
            },
            nested(40),
        ],
        ..Value::default()
    };
    let env = Environment::from([(4, nested(4)), (31, value.clone())]);
    let constructing = EXTERNAL
        + size_of::<Value<'_, '_>>()
        + value_backing(&value)
        + size_of::<Environment<'_, '_>>()
        + environment_backing(&env);
    let mut arena = TransferScratch::new(constructing, at).unwrap();
    let mut cursor = Cursor::default();
    let environment = arena
        .insert_environment(&env, constructing, at, &mut cursor.session())
        .unwrap();
    let value = arena
        .insert_value(&value, constructing, at, &mut cursor.session())
        .unwrap();
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    Fixture {
        arena,
        cursor,
        environment,
        value,
    }
}
fn run(
    fixture: &mut Fixture,
    operation: Operation,
    external: usize,
    at: Span,
) -> Result<Option<ScratchId>, Diagnostic> {
    let Fixture {
        arena,
        cursor,
        environment,
        value,
    } = fixture;
    match operation {
        Operation::Bind => arena
            .bind(*environment, 4, *value, external, at, &mut cursor.session())
            .map(|()| None),
        Operation::Read => {
            arena.copy_binding(*environment, 31, external, at, &mut cursor.session())
        }
        Operation::Project => arena
            .project(*value, "later-λ", external, at, &mut cursor.session())
            .map(Some),
        Operation::ProjectBinding => arena.project_binding(
            *environment,
            31,
            "later-λ",
            external,
            at,
            &mut cursor.session(),
        ),
        Operation::Element => arena
            .element(*value, external, at, &mut cursor.session())
            .map(Some),
    }
}
fn inventory(fixture: &Fixture) -> (usize, usize, usize, usize, usize, usize) {
    (
        fixture.arena.metadata_bytes(),
        fixture.arena.slots.len(),
        fixture.arena.slots.capacity(),
        fixture.arena.free.len(),
        fixture.arena.free.capacity(),
        measured(&fixture.arena),
    )
}
struct Snapshot {
    environment: Environment<'static, 'static>,
    value: Value<'static, 'static>,
    dimensions: Option<EnvironmentDimensions>,
}
impl Snapshot {
    fn new(fixture: &Fixture, at: Span) -> Self {
        Self {
            environment: fixture
                .arena
                .environment(fixture.environment, at)
                .unwrap()
                .clone(),
            value: fixture.arena.value(fixture.value, at).unwrap().clone(),
            dimensions: fixture.arena.slots[fixture.environment.index].environment_dimensions,
        }
    }
    fn bytes(&self) -> usize {
        size_of::<Self>() + environment_backing(&self.environment) + value_backing(&self.value)
    }
}
fn unchanged(
    fixture: &Fixture,
    before: (usize, usize, usize, usize, usize, usize),
    snapshot: &Snapshot,
    at: Span,
) {
    assert_eq!(inventory(fixture), before);
    assert!(fixture.arena.environment(fixture.environment, at).unwrap() == &snapshot.environment);
    assert!(fixture.arena.value(fixture.value, at).unwrap() == &snapshot.value);
    assert_eq!(
        fixture.arena.slots[fixture.environment.index].environment_dimensions,
        snapshot.dimensions
    );
}

fn logical_value(value: &Value<'_, '_>) -> EnvironmentDimensions {
    let mut result = EnvironmentDimensions {
        nodes: 1,
        sites: value.cells.len(),
    };
    for child in
        value
            .fields
            .values()
            .chain(value.items.iter())
            .chain(value.closures.iter().flat_map(|closure| {
                closure
                    .captures
                    .values()
                    .chain(closure.generic_facts.iter())
            }))
    {
        let child = logical_value(child);
        result.nodes += child.nodes;
        result.sites += child.sites;
    }
    result
}
fn logical_environment(value: &Environment<'_, '_>) -> EnvironmentDimensions {
    value.values().fold(
        EnvironmentDimensions { nodes: 0, sites: 0 },
        |mut total, child| {
            let child = logical_value(child);
            total.nodes += child.nodes;
            total.sites += child.sites;
            total
        },
    )
}
fn assert_dimensions(arena: &TransferScratch<'_, '_>, id: ScratchId, at: Span) {
    assert_eq!(
        arena.slots[id.index].environment_dimensions,
        Some(logical_environment(arena.environment(id, at).unwrap()))
    );
}

#[test]
fn delta_bind_retains_other_backing_and_matches_complete_copy_through_leaf_growth() {
    let source = source();
    let at = at(&source);
    let value = Value {
        fields: BTreeMap::from([("retained-ação".repeat(64), nested(8))]),
        ..Value::default()
    };
    let input = (10..21)
        .map(|binding| (binding, value.clone()))
        .collect::<Environment<'_, '_>>();
    let external = EXTERNAL
        + size_of_val(&input)
        + environment_backing(&input)
        + size_of_val(&value)
        + value_backing(&value);
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let env = arena
        .insert_environment(&input, external, at, &mut cursor.session())
        .unwrap();
    let assigned = arena
        .insert_value(&value, external, at, &mut cursor.session())
        .unwrap();
    let retained = arena.environment(env, at).unwrap()[&10]
        .fields
        .first_key_value()
        .unwrap()
        .0
        .as_ptr();
    let assigned_backing = arena
        .value(assigned, at)
        .unwrap()
        .fields
        .first_key_value()
        .unwrap()
        .0
        .as_ptr();
    arena
        .bind(env, 1, assigned, external, at, &mut cursor.session())
        .unwrap();
    {
        let mut budget =
            Budget::new::<Environment<'_, '_>>(external + arena.metadata_bytes(), at).unwrap();
        let expected = full_bind(&input, 1, &value, &mut budget).unwrap();
        assert!(arena.environment(env, at).unwrap() == &expected);
    }
    assert_eq!(arena.environment(env, at).unwrap().len(), 12);
    assert_eq!(
        arena.environment(env, at).unwrap()[&10]
            .fields
            .first_key_value()
            .unwrap()
            .0
            .as_ptr(),
        retained
    );
    assert_ne!(
        arena.environment(env, at).unwrap()[&1]
            .fields
            .first_key_value()
            .unwrap()
            .0
            .as_ptr(),
        assigned_backing
    );
    assert_dimensions(&arena, env, at);
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    let scalar = arena
        .insert_value(&Value::default(), external, at, &mut cursor.session())
        .unwrap();
    arena
        .bind(env, 1, scalar, external, at, &mut cursor.session())
        .unwrap();
    assert!(arena.environment(env, at).unwrap()[&1].empty());
    assert_dimensions(&arena, env, at);
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    arena
        .bind(env, 1, assigned, external, at, &mut cursor.session())
        .unwrap();
    assert_dimensions(&arena, env, at);
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

#[test]
fn delta_bind_keeps_closure_formal_encounters_empty_actual_ordinals_and_cell_multiplicity() {
    let source = rava_source::SourceStore::default()
        .add(
            "bind-ação.rava",
            b"def carry with any T, U(first of T, second of U) ret T =\r\n  return first\r\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let at = at(&source);
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    checker.check_all().unwrap();
    let function =
        TaskFunction::new(CheckedRowView::new(&checker), checker.names["carry"], at).unwrap();
    let first = super::super::super::formal(function, 0, EXTERNAL, at).unwrap();
    let second =
        super::super::super::formal(function, 1, EXTERNAL + first.metadata_bytes(), at).unwrap();
    let mut formals = second.value().formals.clone();
    formals.join(first.value().formals.clone());
    let value = Value {
        local: true,
        formals,
        cells: BTreeSet::from([cell(&source, 7)]),
        closures: vec![
            Closure {
                function,
                captures: Environment::from([(1, nested(3)), (2, Value::default())]),
                generic_facts: vec![first.value().clone(), Value::default()],
            },
            Closure {
                function,
                captures: Environment::new(),
                generic_facts: vec![Value::default(), second.value().clone()],
            },
        ],
        ..Value::default()
    };
    let external = EXTERNAL
        + size_of_val(&value)
        + value_backing(&value)
        + first.metadata_bytes()
        + second.metadata_bytes();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let env = arena
        .insert_environment(&Environment::new(), external, at, &mut cursor.session())
        .unwrap();
    let assigned = arena
        .insert_value(&value, external, at, &mut cursor.session())
        .unwrap();
    for binding in [31, 7, 31] {
        arena
            .bind(env, binding, assigned, external, at, &mut cursor.session())
            .unwrap();
        let stored = &arena.environment(env, at).unwrap()[&binding];
        assert!(stored == &value);
        assert!(
            stored
                .formals
                .encounter
                .iter()
                .map(|atom| atom.ordinal)
                .eq([1, 0])
        );
        for (ordinal, closure) in stored.closures.iter().enumerate() {
            assert!(closure.function.key() == function.key());
            assert_eq!(closure.generic_facts.len(), 2);
            assert!(closure.generic_facts[1 - ordinal].empty());
        }
        assert!(stored.closures[0].captures.contains_key(&2));
        assert!(stored.closures[0].captures[&2].empty());
        assert!(!stored.closures[0].captures.contains_key(&3));
        assert_dimensions(&arena, env, at);
        assert_eq!(arena.metadata_bytes(), measured(&arena));
    }
    assert_eq!(
        arena.slots[env.index].environment_dimensions.unwrap().sites,
        2
    );
    let scalar = arena
        .insert_value(&Value::default(), external, at, &mut cursor.session())
        .unwrap();
    arena
        .bind(env, 31, scalar, external, at, &mut cursor.session())
        .unwrap();
    assert_eq!(
        arena.slots[env.index].environment_dimensions.unwrap().sites,
        1
    );
    assert_dimensions(&arena, env, at);
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

#[test]
fn delta_bind_copy_preserves_cache_but_replace_take_adopt_and_generation_reuse_reset_it() {
    let source = source();
    let at = at(&source);
    // Retain the complete large fixture and its warmed proof as the initial
    // baseline. All lifecycle operations below share one fresh bounded cursor.
    let mut fixture = warmed_fixture(&source);
    assert_dimensions(&fixture.arena, fixture.environment, at);
    let copied = fixture
        .arena
        .copy(
            fixture.environment,
            EXTERNAL,
            at,
            &mut fixture.cursor.session(),
        )
        .unwrap();
    assert_dimensions(&fixture.arena, copied, at);
    fixture
        .arena
        .replace(
            fixture.environment,
            copied,
            EXTERNAL,
            at,
            &mut fixture.cursor.session(),
        )
        .unwrap();
    assert_eq!(
        fixture.arena.slots[fixture.environment.index].environment_dimensions,
        None
    );
    run(&mut fixture, Operation::Bind, EXTERNAL, at).unwrap();
    assert_dimensions(&fixture.arena, fixture.environment, at);
    let mut taken = Some(
        fixture
            .arena
            .take_environment(
                fixture.environment,
                EXTERNAL,
                at,
                &mut fixture.cursor.session(),
            )
            .unwrap(),
    );
    assert_eq!(
        fixture.arena.slots[fixture.environment.index].environment_dimensions,
        None
    );
    let owned_external = EXTERNAL + taken.as_ref().unwrap().metadata_bytes();
    let adopted = fixture
        .arena
        .adopt_environment(
            &mut taken,
            owned_external,
            at,
            &mut fixture.cursor.session(),
        )
        .unwrap();
    assert!(taken.is_none());
    assert_eq!(adopted.index, fixture.environment.index);
    assert_ne!(adopted.generation, fixture.environment.generation);
    assert_eq!(
        fixture.arena.slots[adopted.index].environment_dimensions,
        None
    );
    fixture.environment = adopted;
    run(&mut fixture, Operation::Bind, EXTERNAL, at).unwrap();
    fixture
        .arena
        .remove(adopted, EXTERNAL, at, &mut fixture.cursor.session())
        .unwrap();
    assert_eq!(
        fixture.arena.slots[adopted.index].environment_dimensions,
        None
    );
    let fresh = fixture
        .arena
        .insert_environment(
            &Environment::new(),
            EXTERNAL,
            at,
            &mut fixture.cursor.session(),
        )
        .unwrap();
    assert_eq!(fresh.index, adopted.index);
    assert_ne!(fresh.generation, adopted.generation);
    assert_eq!(
        fixture.arena.slots[fresh.index].environment_dimensions,
        None
    );
    assert_eq!(fixture.arena.metadata_bytes(), measured(&fixture.arena));
}

#[test]
fn delta_bind_fresh_copy_normalizes_a_pruned_value_receipt() {
    let source = source();
    let at = at(&source);
    let input = Value {
        fields: BTreeMap::from([
            ("keep".into(), nested(8)),
            ("drop".repeat(1024), Value::default()),
        ]),
        ..Value::default()
    };
    let external = EXTERNAL + size_of_val(&input) + value_backing(&input);
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let value = arena
        .insert_value(&input, external, at, &mut cursor.session())
        .unwrap();
    let env = arena
        .insert_environment(&Environment::new(), external, at, &mut cursor.session())
        .unwrap();
    arena
        .prune(value, external, at, &mut cursor.session())
        .unwrap();
    assert!(
        arena.owner(value, at).unwrap().backing_bytes()
            > value_backing(arena.value(value, at).unwrap())
    );
    arena
        .bind(env, 7, value, external, at, &mut cursor.session())
        .unwrap();
    assert_eq!(
        arena.owner(env, at).unwrap().backing_bytes(),
        environment_backing(arena.environment(env, at).unwrap())
    );
    assert_dimensions(&arena, env, at);
    arena
        .remove(value, external, at, &mut cursor.session())
        .unwrap();
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

fn warmed_fixture(source: &rava_source::SourceSnapshot) -> Fixture {
    let mut fixture = fixture(source);
    run(&mut fixture, Operation::Bind, EXTERNAL, at(source)).unwrap();
    assert_dimensions(&fixture.arena, fixture.environment, at(source));
    fixture.cursor.work = 0;
    fixture.cursor.peak = 0;
    fixture
}

fn live_padding(count: usize) -> Vec<u8> {
    let mut padding = Vec::new();
    padding.try_reserve_exact(count).unwrap();
    assert_eq!(padding.capacity(), count);
    padding.resize(count, 0);
    padding
}

#[test]
fn cached_delta_bind_exact_and_short_limits_preserve_dimension_proof_and_all_owners() {
    let source = source();
    let at = at(&source);
    for binding in [4, 99] {
        let mut probe = warmed_fixture(&source);
        let snapshot = Snapshot::new(&probe, at);
        let probe_padding = live_padding(0);
        let external = EXTERNAL + snapshot.bytes() + size_of_val(&probe_padding);
        probe
            .arena
            .bind(
                probe.environment,
                binding,
                probe.value,
                external,
                at,
                &mut probe.cursor.session(),
            )
            .unwrap();
        std::hint::black_box((&snapshot, &probe_padding));
        let cost = probe.cursor.work;
        let additional = probe.cursor.peak - external;
        assert!(cost > 0 && cost < MAX_WORK);
        assert!(additional > 0 && additional < MAXIMUM);
        assert_dimensions(&probe.arena, probe.environment, at);
        assert_eq!(probe.arena.metadata_bytes(), measured(&probe.arena));
        for memory in [false, true] {
            let mut exact = warmed_fixture(&source);
            let exact_snapshot = Snapshot::new(&exact, at);
            let exact_base = EXTERNAL + exact_snapshot.bytes() + size_of::<Vec<u8>>();
            let exact_padding = live_padding(if memory {
                MAXIMUM - additional - exact_base
            } else {
                0
            });
            if !memory {
                exact.cursor.work = MAX_WORK - cost;
            }
            exact
                .arena
                .bind(
                    exact.environment,
                    binding,
                    exact.value,
                    exact_base + exact_padding.capacity(),
                    at,
                    &mut exact.cursor.session(),
                )
                .unwrap();
            std::hint::black_box((&exact_snapshot, &exact_padding));
            if memory {
                assert_eq!(exact.cursor.peak, MAXIMUM);
            } else {
                assert_eq!(exact.cursor.work, MAX_WORK);
            }
            assert_dimensions(&exact.arena, exact.environment, at);
            assert_eq!(exact.arena.metadata_bytes(), measured(&exact.arena));
            let mut short = warmed_fixture(&source);
            let snapshot = Snapshot::new(&short, at);
            let before = inventory(&short);
            let short_base = EXTERNAL + snapshot.bytes() + size_of::<Vec<u8>>();
            let short_padding = live_padding(if memory {
                MAXIMUM - additional + 1 - short_base
            } else {
                0
            });
            if !memory {
                short.cursor.work = MAX_WORK - cost + 1;
            }
            let error = short
                .arena
                .bind(
                    short.environment,
                    binding,
                    short.value,
                    short_base + short_padding.capacity(),
                    at,
                    &mut short.cursor.session(),
                )
                .err()
                .unwrap();
            std::hint::black_box(&short_padding);
            validate(&error, &source);
            let maximum = if memory { MAXIMUM } else { MAX_WORK };
            budget_facts(&error, maximum, maximum + 1);
            unchanged(&short, before, &snapshot, at);
        }
    }
}

#[test]
fn cached_delta_bind_counts_all_retained_nodes_and_cell_sites_before_assigned_copy() {
    let source = source();
    let at = at(&source);
    for sites in [false, true] {
        let assigned = if sites {
            Value {
                cells: BTreeSet::from([cell(&source, 7), cell(&source, 11)]),
                ..Value::default()
            }
        } else {
            Value::default()
        };
        let external = EXTERNAL + size_of_val(&assigned) + value_backing(&assigned);
        let mut arena = TransferScratch::new(external, at).unwrap();
        let mut cursor = Cursor::default();
        let value = arena
            .insert_value(&assigned, external, at, &mut cursor.session())
            .unwrap();
        let env = arena
            .insert_environment(&Environment::new(), external, at, &mut cursor.session())
            .unwrap();
        let count = if sites {
            MAX_MATERIALIZED_TYPE_NODES / 2
        } else {
            MAX_MATERIALIZED_TYPE_NODES
        };
        // Each fixture insertion gets its own bounded operation session. The
        // measured overflow below uses one fresh shared cursor without resets.
        for binding in 0..count {
            cursor.work = 0;
            arena
                .bind(env, binding, value, external, at, &mut cursor.session())
                .unwrap();
        }
        assert_dimensions(&arena, env, at);
        let dimensions = arena.slots[env.index].environment_dimensions.unwrap();
        assert_eq!(dimensions.nodes, count);
        assert_eq!(
            dimensions.sites,
            if sites {
                MAX_MATERIALIZED_TYPE_NODES
            } else {
                0
            }
        );
        let retained = arena.metadata_bytes();
        assert_eq!(retained, measured(&arena));
        cursor.work = 0;
        let error = arena
            .bind(env, count, value, external, at, &mut cursor.session())
            .err()
            .unwrap();
        validate(&error, &source);
        assert!(
            error
                .message
                .contains(if sites { "cell sites" } else { "nodes" })
        );
        budget_facts(
            &error,
            MAX_MATERIALIZED_TYPE_NODES,
            MAX_MATERIALIZED_TYPE_NODES + 1,
        );
        assert_eq!(arena.environment(env, at).unwrap().len(), count);
        assert_eq!(
            arena.slots[env.index].environment_dimensions,
            Some(dimensions)
        );
        assert_eq!(arena.metadata_bytes(), retained);
        assert!(cursor.work > 0 && cursor.work < MAX_WORK);
    }
}

#[test]
fn exact_and_one_byte_short_peaks_cover_candidates_old_owners_and_later_children() {
    let source = source();
    let at = at(&source);
    for operation in [
        Operation::Bind,
        Operation::Read,
        Operation::Project,
        Operation::ProjectBinding,
        Operation::Element,
    ] {
        let mut probe = fixture(&source);
        let snapshot = Snapshot::new(&probe, at);
        let external = EXTERNAL + snapshot.bytes();
        probe.cursor.peak = 0;
        run(&mut probe, operation, external, at).unwrap();
        let additional = probe.cursor.peak - external;
        assert!(additional > 0 && additional < MAXIMUM);
        assert_eq!(probe.arena.metadata_bytes(), measured(&probe.arena));
        for _ in 0..3 {
            let mut exact = fixture(&source);
            exact.cursor.peak = 0;
            run(&mut exact, operation, MAXIMUM - additional, at).unwrap();
            assert_eq!(exact.cursor.peak, MAXIMUM);
            assert_eq!(exact.arena.metadata_bytes(), measured(&exact.arena));
            let mut short = fixture(&source);
            let snapshot = Snapshot::new(&short, at);
            assert!(EXTERNAL + snapshot.bytes() <= MAXIMUM - additional + 1);
            let before = inventory(&short);
            let work = short.cursor.work;
            let error = run(&mut short, operation, MAXIMUM - additional + 1, at)
                .err()
                .unwrap();
            validate(&error, &source);
            budget_facts(&error, MAXIMUM, MAXIMUM + 1);
            unchanged(&short, before, &snapshot, at);
            assert!(short.cursor.work >= work);
        }
    }
}

#[test]
fn exact_and_one_step_short_work_retains_previous_inputs_capacities_and_peak() {
    let source = source();
    let at = at(&source);
    for operation in [
        Operation::Bind,
        Operation::Read,
        Operation::Project,
        Operation::ProjectBinding,
        Operation::Element,
    ] {
        let mut probe = fixture(&source);
        let snapshot = Snapshot::new(&probe, at);
        let before = probe.cursor.work;
        run(&mut probe, operation, EXTERNAL + snapshot.bytes(), at).unwrap();
        let cost = probe.cursor.work - before;
        assert!(cost > 0 && cost < MAX_WORK);
        let mut exact = fixture(&source);
        exact.cursor.work = MAX_WORK - cost;
        run(&mut exact, operation, EXTERNAL, at).unwrap();
        assert_eq!(exact.cursor.work, MAX_WORK);
        let mut short = fixture(&source);
        let snapshot = Snapshot::new(&short, at);
        let before = inventory(&short);
        let peak = short.cursor.peak;
        short.cursor.work = MAX_WORK - cost + 1;
        let error = run(&mut short, operation, EXTERNAL + snapshot.bytes(), at)
            .err()
            .unwrap();
        validate(&error, &source);
        budget_facts(&error, MAX_WORK, MAX_WORK + 1);
        assert_eq!(short.cursor.work, MAX_WORK + 1);
        assert!(short.cursor.peak >= peak);
        unchanged(&short, before, &snapshot, at);
    }
}

#[test]
fn long_utf8_query_is_charged_before_any_selected_value_copy() {
    let source = source();
    let at = at(&source);
    let name = "é😸\\".repeat(1024);
    let input = Value {
        fields: BTreeMap::from([(name.clone(), nested(32))]),
        ..Value::default()
    };
    let external = EXTERNAL
        + size_of::<String>()
        + name.capacity()
        + size_of::<Value<'_, '_>>()
        + value_backing(&input);
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let value = arena
        .insert_value(&input, external, at, &mut cursor.session())
        .unwrap();
    let before = (
        arena.metadata_bytes(),
        arena.slots.len(),
        arena.slots.capacity(),
        arena.free.capacity(),
    );
    // One stored key permits one full query-prefix comparison. Place the
    // refusal at that exact precharge, before selecting/copying its deep value.
    let query = 1 + (2 * name.len() + 1);
    cursor.work = MAX_WORK - 5 - query + 1;
    let work = cursor.work;
    let error = arena
        .project(value, &name, external, at, &mut cursor.session())
        .err()
        .unwrap();
    assert_eq!(cursor.work, work + 5 + query);
    validate(&error, &source);
    budget_facts(&error, MAX_WORK, work + 5 + query);
    assert_eq!(
        before,
        (
            arena.metadata_bytes(),
            arena.slots.len(),
            arena.slots.capacity(),
            arena.free.capacity()
        )
    );
    assert!(arena.value(value, at).unwrap() == &input);
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

#[test]
fn wrong_kind_and_stale_operands_refuse_without_changing_existing_arena_owners() {
    let source = source();
    let at = at(&source);
    let mut fixture = fixture(&source);
    let snapshot = Snapshot::new(&fixture, at);
    let external = EXTERNAL + snapshot.bytes();
    let before = inventory(&fixture);
    let Fixture {
        arena,
        cursor,
        environment,
        value,
    } = &mut fixture;
    for result in [
        arena.bind(*value, 4, *value, external, at, &mut cursor.session()),
        arena.bind(
            *environment,
            4,
            *environment,
            external,
            at,
            &mut cursor.session(),
        ),
        arena
            .copy_binding(*value, 4, external, at, &mut cursor.session())
            .map(|_| ()),
        arena
            .project_binding(*value, 31, "later-λ", external, at, &mut cursor.session())
            .map(|_| ()),
        arena
            .project(*environment, "later-λ", external, at, &mut cursor.session())
            .map(|_| ()),
        arena
            .element(*environment, external, at, &mut cursor.session())
            .map(|_| ()),
    ] {
        reference(&result.unwrap_err(), &source);
    }
    unchanged(&fixture, before, &snapshot, at);
    let stale = fixture.value;
    fixture
        .arena
        .remove(stale, external, at, &mut fixture.cursor.session())
        .unwrap();
    let scalar = Value::default();
    let reused = fixture
        .arena
        .insert_value(
            &scalar,
            external + size_of::<Value<'_, '_>>(),
            at,
            &mut fixture.cursor.session(),
        )
        .unwrap();
    assert_eq!(reused.index, stale.index);
    assert_ne!(reused.generation, stale.generation);
    let before = inventory(&fixture);
    let error = fixture
        .arena
        .project(
            stale,
            "later-λ",
            external + size_of::<Value<'_, '_>>(),
            at,
            &mut fixture.cursor.session(),
        )
        .err()
        .unwrap();
    reference(&error, &source);
    assert_eq!(inventory(&fixture), before);
    assert!(fixture.arena.value(reused, at).unwrap().empty());
}

#[test]
fn selected_and_item_depth_refusals_are_located_before_unadmitted_descent() {
    let source = source();
    let at = at(&source);
    let input = Value {
        fields: BTreeMap::from([("selected".into(), nested(MAX_TYPE_DEPTH + 1))]),
        items: vec![nested(MAX_TYPE_DEPTH + 1)],
        ..Value::default()
    };
    let external = EXTERNAL + size_of::<Value<'_, '_>>() + value_backing(&input);
    let mut cursor = Cursor::default();
    for operation in [0, 1] {
        let work = cursor.work;
        let error = cursor
            .session()
            .run(external + operand_workspace(), at, |budget| {
                if operation == 0 {
                    project(&input, "selected", budget)
                } else {
                    element(&input, budget)
                }
            })
            .err()
            .unwrap();
        validate(&error, &source);
        budget_facts(&error, MAX_TYPE_DEPTH, MAX_TYPE_DEPTH + 1);
        assert!(cursor.work > work);
    }
    let valid = Value {
        fields: BTreeMap::from([("selected".into(), nested(MAX_TYPE_DEPTH))]),
        ..Value::default()
    };
    let result = cursor
        .session()
        .run(
            EXTERNAL + size_of::<Value<'_, '_>>() + value_backing(&valid) + operand_workspace(),
            at,
            |budget| project(&valid, "selected", budget),
        )
        .unwrap();
    assert!(result.value() == &nested(MAX_TYPE_DEPTH));
    assert_eq!(
        result.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>() + value_backing(result.value())
    );
}

#[test]
fn refusal_ranges_keep_original_utf8_bytes_with_every_authored_line_ending() {
    for newline in ["\n", "\r\n", "\r"] {
        let source = source_with_newline(newline);
        let at = at(&source);
        assert_eq!(at.range().start, "# pré😸".len() + newline.len());
        let mut arena = TransferScratch::new(EXTERNAL, at).unwrap();
        let mut cursor = Cursor::default();
        let input = Environment::new();
        let environment = arena
            .insert_environment(
                &input,
                EXTERNAL + size_of::<Environment<'_, '_>>(),
                at,
                &mut cursor.session(),
            )
            .unwrap();
        let before = measured(&arena);
        let error = arena
            .project(environment, "field", EXTERNAL, at, &mut cursor.session())
            .err()
            .unwrap();
        reference(&error, &source);
        assert!(
            error
                .labels
                .iter()
                .any(|label| label.span == at && label.primary)
        );
        assert_eq!(source.slice(at).unwrap(), "def");
        assert_eq!(arena.metadata_bytes(), before);
    }
}
