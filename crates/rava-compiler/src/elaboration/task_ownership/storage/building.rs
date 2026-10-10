//! One consuming construction operation owns every partial task fact.
use super::*;
use std::marker::PhantomData;

type Brand<'build> = PhantomData<fn(&'build mut ()) -> &'build mut ()>;

pub(in crate::elaboration::task_ownership) struct BuiltValue<'build, 'a, 'm> {
    value: Value<'a, 'm>,
    bytes: usize,
    base: usize,
    height: usize,
    brand: Brand<'build>,
}
pub(in crate::elaboration::task_ownership) struct BuiltGenericFacts<'build, 'a, 'm> {
    value: GenericFacts<'a, 'm>,
    bytes: usize,
    brand: Brand<'build>,
}
pub(in crate::elaboration::task_ownership) struct TemporaryCharge<'build> {
    bytes: usize,
    brand: Brand<'build>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expected {
    Value,
    Generics,
}
// A completed Value stays inline until the closure ends and its builder drops.
// This fixed carrier is admitted in BuilderWorkspace beside the final header.
#[allow(clippy::large_enum_variant)]
enum Completed<'a, 'm> {
    Value(Value<'a, 'm>),
    Generics(GenericFacts<'a, 'm>),
}
pub(in crate::elaboration::task_ownership) struct ValueBuilder<'build, 'a, 'm> {
    budget: &'build mut Budget,
    expected: Expected,
    completed: Option<Completed<'a, 'm>>,
    values: usize,
    generics: usize,
    temporaries: usize,
    poisoned: bool,
    brand: Brand<'build>,
}

type BuilderWorkspace<'build, 'a, 'm> = (
    ValueBuilder<'build, 'a, 'm>,
    Expected,
    [Completed<'a, 'm>; 2],
    [BuiltValue<'build, 'a, 'm>; 2],
    Option<BuiltValue<'build, 'a, 'm>>,
    BuiltGenericFacts<'build, 'a, 'm>,
    &'build mut Budget,
    &'build mut bool,
    &'build mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    &'build mut ValueBuilder<'build, 'a, 'm>,
    [Span; 2],
    bool,
    [TemporaryCharge<'build>; 2],
    [GenericFacts<'a, 'm>; 2],
    Option<GenericFacts<'a, 'm>>,
    [String; 2],
    Result<String, Diagnostic>,
    [std::collections::btree_map::Entry<'build, String, Value<'a, 'm>>; 2],
    &'build str,
    [&'build Value<'a, 'm>; 2],
    [&'build mut Option<BuiltValue<'build, 'a, 'm>>; 2],
    [usize; 16],
    Result<(Value<'a, 'm>, usize), Diagnostic>,
    Result<BuiltValue<'build, 'a, 'm>, Diagnostic>,
    Result<BuiltGenericFacts<'build, 'a, 'm>, Diagnostic>,
    Result<TemporaryCharge<'build>, Diagnostic>,
    [Result<(), Diagnostic>; 2],
);
fn workspace() -> usize {
    size_of::<BuilderWorkspace<'_, '_, '_>>()
}
fn failure(detail: &str, at: Span) -> Diagnostic {
    interface_concepts::reference_failure("task fact construction", detail, at)
}

fn execute<'a, 'm>(
    budget: &mut Budget,
    expected: Expected,
    operation: impl for<'build> FnOnce(&mut ValueBuilder<'build, 'a, 'm>) -> Result<(), Diagnostic>,
) -> Result<Completed<'a, 'm>, Diagnostic> {
    budget.reserve(workspace())?;
    let completed = {
        let mut builder = ValueBuilder {
            budget: &mut *budget,
            expected,
            completed: None,
            values: 0,
            generics: 0,
            temporaries: 0,
            poisoned: false,
            brand: PhantomData,
        };
        operation(&mut builder)?;
        builder.budget.tick(6)?;
        if builder.poisoned
            || builder.values != 0
            || builder.generics != 0
            || builder.temporaries != 0
        {
            return Err(failure(
                "The completed operation must consume every partial fact and temporary charge.",
                builder.budget.at,
            ));
        }
        builder.completed.take().ok_or_else(|| {
            failure(
                "The operation must complete exactly one fact of its requested kind.",
                builder.budget.at,
            )
        })?
    };
    budget.release(workspace());
    Ok(completed)
}
pub(super) fn value<'a, 'm>(
    budget: &mut Budget,
    operation: impl for<'build> FnOnce(&mut ValueBuilder<'build, 'a, 'm>) -> Result<(), Diagnostic>,
) -> Result<Value<'a, 'm>, Diagnostic> {
    match execute(budget, Expected::Value, operation)? {
        Completed::Value(value) => Ok(value),
        Completed::Generics(_) => unreachable!("checked completion kind"),
    }
}
pub(super) fn generic_facts<'a, 'm>(
    budget: &mut Budget,
    operation: impl for<'build> FnOnce(&mut ValueBuilder<'build, 'a, 'm>) -> Result<(), Diagnostic>,
) -> Result<GenericFacts<'a, 'm>, Diagnostic> {
    match execute(budget, Expected::Generics, operation)? {
        Completed::Generics(value) => Ok(value),
        Completed::Value(_) => unreachable!("checked completion kind"),
    }
}

fn search_work(count: usize, bytes: usize) -> usize {
    let comparisons = crate::package::interface::admission::btree_comparisons(count);
    comparisons
        .saturating_mul(bytes.saturating_mul(2).saturating_add(1))
        .saturating_add(1)
}

impl<'build, 'a, 'm> ValueBuilder<'build, 'a, 'm> {
    fn checked<T>(
        &mut self,
        operation: impl FnOnce(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        if let Err(error) = self.budget.tick(2) {
            self.poisoned = true;
            return Err(error);
        }
        if self.poisoned || self.completed.is_some() {
            self.poisoned = true;
            return Err(failure(
                "Construction needs an unfinished operation with no earlier refusal.",
                self.budget.at,
            ));
        }
        let result = operation(self);
        if result.is_err() {
            self.poisoned = true;
        }
        result
    }
    pub(in crate::elaboration::task_ownership) fn reference(&mut self, detail: &str) -> Diagnostic {
        self.poisoned = true;
        failure(detail, self.budget.at)
    }
    pub(in crate::elaboration::task_ownership) fn allocation(&mut self) -> Diagnostic {
        self.poisoned = true;
        self.budget.allocation()
    }
    pub(in crate::elaboration::task_ownership) fn charge(
        &mut self,
        count: usize,
    ) -> Result<(), Diagnostic> {
        self.checked(|this| this.budget.tick(count))
    }
    /// One borrowed shared query retains the exclusive construction capability.
    /// Its return can borrow checked inputs; the local charge callback cannot
    /// escape or perform another builder operation while it owns this loan.
    pub(in crate::elaboration::task_ownership) fn with_shared_work<T>(
        &mut self,
        operation: impl FnOnce(&mut dyn FnMut(usize) -> Result<(), Diagnostic>) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        self.checked(|this| {
            let mut refused = false;
            let result = {
                let budget = &mut *this.budget;
                let mut charge = |count| {
                    budget.tick(count).inspect_err(|_| {
                        refused = true;
                    })
                };
                operation(&mut charge)
            };
            if refused {
                this.poisoned = true;
            }
            result
        })
    }
    pub(in crate::elaboration::task_ownership) fn with_source<T>(
        &mut self,
        at: Span,
        operation: impl FnOnce(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        let previous = self.budget.at;
        self.budget.at = at;
        let result = self.checked(operation);
        self.budget.at = previous;
        result
    }
    pub(in crate::elaboration::task_ownership) fn type_node(
        &mut self,
        depth: usize,
    ) -> Result<(), Diagnostic> {
        self.checked(|this| {
            this.budget.tick(1)?;
            if depth >= MAX_TYPE_DEPTH {
                return Err(this.budget.failure(
                    "task capture type levels",
                    MAX_TYPE_DEPTH - 1,
                    depth,
                ));
            }
            this.budget.values += 1;
            if this.budget.values > MAX_MATERIALIZED_TYPE_NODES {
                return Err(this.budget.failure(
                    "task capture nodes",
                    MAX_MATERIALIZED_TYPE_NODES,
                    this.budget.values,
                ));
            }
            Ok(())
        })
    }
    fn leaf(
        &mut self,
        depth: usize,
        local: bool,
    ) -> Result<BuiltValue<'build, 'a, 'm>, Diagnostic> {
        self.checked(|this| {
            this.budget.enter(depth)?;
            this.budget.reserve(size_of::<BuiltValue<'_, '_, '_>>())?;
            this.values += 1;
            Ok(BuiltValue {
                value: Value {
                    local,
                    ..Value::default()
                },
                bytes: size_of::<BuiltValue<'_, '_, '_>>(),
                base: depth,
                height: 0,
                brand: PhantomData,
            })
        })
    }
    pub(in crate::elaboration::task_ownership) fn empty(
        &mut self,
        depth: usize,
    ) -> Result<BuiltValue<'build, 'a, 'm>, Diagnostic> {
        self.leaf(depth, false)
    }
    pub(in crate::elaboration::task_ownership) fn local(
        &mut self,
        depth: usize,
    ) -> Result<BuiltValue<'build, 'a, 'm>, Diagnostic> {
        self.leaf(depth, true)
    }
    pub(in crate::elaboration::task_ownership) fn formal(
        &mut self,
        function: TaskFunction<'a, 'm>,
        ordinal: usize,
        depth: usize,
    ) -> Result<BuiltValue<'build, 'a, 'm>, Diagnostic> {
        self.checked(|this| {
            this.budget.reserve(size_of::<BuiltValue<'_, '_, '_>>())?;
            let before = this.budget.used;
            let value = build_formal_value_at(function, ordinal, depth, this.budget)?;
            this.values += 1;
            Ok(BuiltValue {
                value,
                bytes: size_of::<BuiltValue<'_, '_, '_>>() + this.budget.used - before,
                base: depth,
                height: 0,
                brand: PhantomData,
            })
        })
    }
    pub(in crate::elaboration::task_ownership) fn copy(
        &mut self,
        input: &Value<'a, 'm>,
        depth: usize,
    ) -> Result<BuiltValue<'build, 'a, 'm>, Diagnostic> {
        self.checked(|this| {
            this.budget.reserve(size_of::<BuiltValue<'_, '_, '_>>())?;
            let before = this.budget.used;
            let (value, height) = build_value_at(input, depth, this.budget)?;
            this.values += 1;
            Ok(BuiltValue {
                value,
                bytes: size_of::<BuiltValue<'_, '_, '_>>() + this.budget.used - before,
                base: depth,
                height,
                brand: PhantomData,
            })
        })
    }
    pub(in crate::elaboration::task_ownership) fn empty_fact(
        &mut self,
        value: &BuiltValue<'build, 'a, 'm>,
    ) -> Result<bool, Diagnostic> {
        self.checked(|this| {
            this.budget.tick(14)?;
            Ok(value.value.empty())
        })
    }
    pub(in crate::elaboration::task_ownership) fn materialized_nodes(
        &mut self,
    ) -> Result<usize, Diagnostic> {
        self.checked(|this| {
            this.budget.tick(1)?;
            Ok(this.budget.values)
        })
    }
    pub(in crate::elaboration::task_ownership) fn projected(
        &mut self,
        parent: &Value<'a, 'm>,
        selected: Option<&Value<'a, 'm>>,
        depth: usize,
    ) -> Result<BuiltValue<'build, 'a, 'm>, Diagnostic> {
        self.checked(|this| {
            this.budget.reserve(size_of::<BuiltValue<'_, '_, '_>>())?;
            let before = this.budget.used;
            let (value, height) =
                build_value_inner::<true>(Input::Project { selected, parent }, depth, this.budget)?;
            this.values += 1;
            Ok(BuiltValue {
                value,
                bytes: size_of::<BuiltValue<'_, '_, '_>>() + this.budget.used - before,
                base: depth,
                height,
                brand: PhantomData,
            })
        })
    }
    pub(in crate::elaboration::task_ownership) fn generics(
        &mut self,
    ) -> Result<BuiltGenericFacts<'build, 'a, 'm>, Diagnostic> {
        self.checked(|this| {
            this.budget.tick(1)?;
            this.budget
                .reserve(size_of::<BuiltGenericFacts<'_, '_, '_>>())?;
            this.generics += 1;
            Ok(BuiltGenericFacts {
                value: Vec::new(),
                bytes: size_of::<BuiltGenericFacts<'_, '_, '_>>(),
                brand: PhantomData,
            })
        })
    }
    fn child_height(
        &mut self,
        base: usize,
        child: &Option<BuiltValue<'build, 'a, 'm>>,
    ) -> Result<usize, Diagnostic> {
        self.budget.tick(3)?;
        let child = child
            .as_ref()
            .ok_or_else(|| failure("Assembly needs its unconsumed child fact.", self.budget.at))?;
        let depth = base.saturating_add(child.height);
        if depth > MAX_TYPE_DEPTH {
            return Err(self
                .budget
                .failure("task capture type levels", MAX_TYPE_DEPTH, depth));
        }
        Ok(child.height)
    }
    pub(in crate::elaboration::task_ownership) fn field(
        &mut self,
        parent: &mut BuiltValue<'build, 'a, 'm>,
        name: &str,
        child: &mut Option<BuiltValue<'build, 'a, 'm>>,
    ) -> Result<(), Diagnostic> {
        self.checked(|this| {
            let height = this.child_height(parent.base.saturating_add(1), child)? + 1;
            let old_tree = tree_bytes::<String, Value<'a, 'm>>(parent.value.fields.len());
            let new_tree = tree_bytes::<String, Value<'a, 'm>>(parent.value.fields.len() + 1);
            // The owned entry key and replacement tree coexist with the parent
            // and child. Admit their complete preparation before the one search;
            // a metadata refusal can therefore precede a duplicate-name refusal.
            let before = this.budget.used;
            let prepared = (|| {
                this.budget.reserve(new_tree)?;
                let name = this.budget.text(name)?;
                this.budget
                    .tick(search_work(parent.value.fields.len(), name.len()))?;
                this.budget.tick(8)?;
                Ok(name)
            })();
            let name = match prepared {
                Ok(name) => name,
                Err(error) => {
                    this.budget.release(this.budget.used - before);
                    return Err(error);
                }
            };
            let name_bytes = name.capacity();
            match parent.value.fields.entry(name) {
                std::collections::btree_map::Entry::Occupied(_) => {
                    this.budget.release(new_tree + name_bytes);
                    Err(failure(
                        "A constructed field needs a unique name.",
                        this.budget.at,
                    ))
                }
                std::collections::btree_map::Entry::Vacant(entry) => {
                    // Every fallible admission is complete before child take
                    // and publication into the parent's vacant slot.
                    let child = child.take().expect("prepared field child");
                    let backing = child.bytes - size_of::<BuiltValue<'_, '_, '_>>();
                    entry.insert(child.value);
                    parent.bytes += backing + name_bytes + new_tree - old_tree;
                    parent.height = parent.height.max(height);
                    this.values -= 1;
                    this.budget
                        .release(old_tree + size_of::<BuiltValue<'_, '_, '_>>());
                    Ok(())
                }
            }
        })
    }
    fn growth(
        &mut self,
        input: &GenericFacts<'a, 'm>,
    ) -> Result<Option<GenericFacts<'a, 'm>>, Diagnostic> {
        self.budget.tick(2)?;
        let words = size_of::<Value<'a, 'm>>().div_ceil(size_of::<usize>());
        if input.len() < input.capacity() {
            self.budget.tick(words + 5)?;
            return Ok(None);
        }
        let next = input.len().saturating_mul(2).max(4);
        let result = self.budget.vector(next)?;
        admit_moves(self.budget, input.len().saturating_add(1), words)?;
        Ok(Some(result))
    }
    fn append(
        &mut self,
        values: &mut GenericFacts<'a, 'm>,
        growth: Option<GenericFacts<'a, 'm>>,
        value: Value<'a, 'm>,
    ) -> usize {
        let old_bytes = values.capacity() * size_of::<Value<'a, 'm>>();
        if let Some(mut next) = growth {
            let new_bytes = next.capacity() * size_of::<Value<'a, 'm>>();
            let mut old = std::mem::take(values);
            next.append(&mut old);
            next.push(value);
            drop(old);
            *values = next;
            self.budget.release(old_bytes);
            new_bytes - old_bytes
        } else {
            values.push(value);
            0
        }
    }
    pub(in crate::elaboration::task_ownership) fn item(
        &mut self,
        parent: &mut BuiltValue<'build, 'a, 'm>,
        child: &mut Option<BuiltValue<'build, 'a, 'm>>,
    ) -> Result<(), Diagnostic> {
        self.checked(|this| {
            let height = this.child_height(parent.base.saturating_add(1), child)? + 1;
            let growth = this.growth(&parent.value.items)?;
            let child = child.take().expect("prepared item child");
            let backing = child.bytes - size_of::<BuiltValue<'_, '_, '_>>();
            let grown = this.append(&mut parent.value.items, growth, child.value);
            parent.bytes += backing + grown;
            parent.height = parent.height.max(height);
            this.values -= 1;
            this.budget.release(size_of::<BuiltValue<'_, '_, '_>>());
            Ok(())
        })
    }
    pub(in crate::elaboration::task_ownership) fn ordinal(
        &mut self,
        parent: &mut BuiltGenericFacts<'build, 'a, 'm>,
        child: &mut Option<BuiltValue<'build, 'a, 'm>>,
    ) -> Result<(), Diagnostic> {
        self.checked(|this| {
            this.child_height(0, child)?;
            let growth = this.growth(&parent.value)?;
            let child = child.take().expect("prepared generic child");
            let backing = child.bytes - size_of::<BuiltValue<'_, '_, '_>>();
            let grown = this.append(&mut parent.value, growth, child.value);
            parent.bytes += backing + grown;
            this.values -= 1;
            this.budget.release(size_of::<BuiltValue<'_, '_, '_>>());
            Ok(())
        })
    }
    pub(in crate::elaboration::task_ownership) fn dispose_if_empty(
        &mut self,
        child: &mut Option<BuiltValue<'build, 'a, 'm>>,
    ) -> Result<bool, Diagnostic> {
        self.checked(|this| {
            // The seven Value inventories and the two formal inventories are
            // constant header inspections. Admit the whole decision and drop
            // before inspecting or consuming this operation's branded owner.
            this.budget.tick(14)?;
            let value = child.as_ref().ok_or_else(|| {
                failure(
                    "Empty summary disposal needs its unconsumed child.",
                    this.budget.at,
                )
            })?;
            if !value.value.empty() {
                return Ok(false);
            }
            let value = child.take().expect("prepared empty summary");
            let bytes = value.bytes;
            drop(value);
            this.values -= 1;
            this.budget.release(bytes);
            // Materialized nodes and work remain cumulative for this query.
            Ok(true)
        })
    }
    #[cfg(test)]
    pub(in crate::elaboration::task_ownership) fn discard_value(
        &mut self,
        value: BuiltValue<'build, 'a, 'm>,
    ) -> Result<(), Diagnostic> {
        self.checked(|this| {
            this.budget.tick(2)?;
            let bytes = value.bytes;
            drop(value);
            this.values -= 1;
            this.budget.release(bytes);
            Ok(())
        })
    }
    #[cfg(test)]
    pub(in crate::elaboration::task_ownership) fn discard_generics(
        &mut self,
        value: BuiltGenericFacts<'build, 'a, 'm>,
    ) -> Result<(), Diagnostic> {
        self.checked(|this| {
            this.budget.tick(2)?;
            let bytes = value.bytes;
            drop(value);
            this.generics -= 1;
            this.budget.release(bytes);
            Ok(())
        })
    }
    pub(in crate::elaboration::task_ownership) fn reserve_temporary(
        &mut self,
        bytes: usize,
    ) -> Result<TemporaryCharge<'build>, Diagnostic> {
        self.checked(|this| {
            this.budget.tick(2)?;
            this.budget
                .reserve(bytes.saturating_add(size_of::<TemporaryCharge<'_>>()))?;
            this.temporaries += 1;
            Ok(TemporaryCharge {
                bytes,
                brand: PhantomData,
            })
        })
    }
    pub(in crate::elaboration::task_ownership) fn reconcile_temporary(
        &mut self,
        charge: &mut TemporaryCharge<'build>,
        bytes: usize,
    ) -> Result<(), Diagnostic> {
        self.checked(|this| {
            this.budget.tick(3)?;
            if bytes > charge.bytes {
                this.budget.reserve(bytes - charge.bytes)?;
            } else {
                this.budget.release(charge.bytes - bytes);
            }
            charge.bytes = bytes;
            Ok(())
        })
    }
    pub(in crate::elaboration::task_ownership) fn transfer_temporary(
        &mut self,
        parent: &mut TemporaryCharge<'build>,
        child: TemporaryCharge<'build>,
    ) -> Result<(), Diagnostic> {
        self.checked(|this| {
            this.budget.tick(4)?;
            let bytes = parent
                .bytes
                .checked_add(child.bytes)
                .ok_or_else(|| this.budget.allocation())?;
            parent.bytes = bytes;
            this.temporaries -= 1;
            this.budget.release(size_of::<TemporaryCharge<'_>>());
            Ok(())
        })
    }
    pub(in crate::elaboration::task_ownership) fn release_temporary(
        &mut self,
        charge: TemporaryCharge<'build>,
    ) -> Result<(), Diagnostic> {
        self.checked(|this| {
            this.budget.tick(2)?;
            this.temporaries -= 1;
            this.budget
                .release(charge.bytes + size_of::<TemporaryCharge<'_>>());
            Ok(())
        })
    }
    fn completion(&mut self, expected: Expected) -> Result<(), Diagnostic> {
        self.budget.tick(4)?;
        let (values, generics) = match expected {
            Expected::Value => (1, 0),
            Expected::Generics => (0, 1),
        };
        if self.expected != expected
            || self.values != values
            || self.generics != generics
            || self.temporaries != 0
        {
            return Err(failure(
                "Completion needs the requested final fact and no other pending owner or temporary charge.",
                self.budget.at,
            ));
        }
        Ok(())
    }
    pub(in crate::elaboration::task_ownership) fn complete_value(
        &mut self,
        value: BuiltValue<'build, 'a, 'm>,
    ) -> Result<(), Diagnostic> {
        self.checked(|this| {
            this.completion(Expected::Value)?;
            this.completed = Some(Completed::Value(value.value));
            this.values = 0;
            this.budget.release(size_of::<BuiltValue<'_, '_, '_>>());
            Ok(())
        })
    }
    pub(in crate::elaboration::task_ownership) fn complete_generics(
        &mut self,
        value: BuiltGenericFacts<'build, 'a, 'm>,
    ) -> Result<(), Diagnostic> {
        self.checked(|this| {
            this.completion(Expected::Generics)?;
            this.completed = Some(Completed::Generics(value.value));
            this.generics = 0;
            this.budget
                .release(size_of::<BuiltGenericFacts<'_, '_, '_>>());
            Ok(())
        })
    }
}

fn admit_moves(budget: &mut Budget, count: usize, words: usize) -> Result<(), Diagnostic> {
    budget.tick(count.saturating_mul(words).saturating_add(8))
}

#[cfg(test)]
mod tests;
