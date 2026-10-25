//! Internal interface identity uses recorded declarations in every reference slot.
use super::*;
use super::{
    admission::Budget,
    views::{self, Key, Row, Shape, Type},
};
use crate::{elaboration::interface_concepts::InterfaceConcept, standard_intrinsics::Calls};
use rava_source::identity::{InlineType, SymbolKind};
use std::mem::size_of;

fn failure(package: &Package, detail: &str) -> Diagnostic {
    crate::elaboration::interface_concepts::reference_failure(
        package.manifest_source.name(),
        detail,
        package
            .manifest_source
            .span(0..0)
            .expect("empty source span"),
    )
}

pub(super) struct Closure<'a> {
    shapes: &'a [(&'a str, Row<'a>)],
    pub(super) selected: Vec<bool>,
    pub(super) queue: Vec<usize>,
    work: usize,
}
impl<'a> Closure<'a> {
    pub(super) fn new(
        shapes: &'a [(&'a str, Row<'a>)],
        budget: &mut Budget,
    ) -> Result<Self, Diagnostic> {
        let mut selected = budget.vector(shapes.len())?;
        selected.resize(shapes.len(), false);
        Ok(Self {
            shapes,
            selected,
            queue: budget.vector(shapes.len())?,
            work: 0,
        })
    }
    pub(super) fn name(&mut self, name: &str) {
        if let Ok(i) = self.shapes.binary_search_by_key(&name, |(name, _)| name)
            && !self.selected[i]
        {
            self.selected[i] = true;
            self.queue.push(i);
        }
    }
    fn visit(&mut self, depth: usize, budget: &Budget) -> Result<(), Diagnostic> {
        self.work = self.work.saturating_add(1);
        if depth >= 128 || self.work > 1_000_000 {
            return Err(budget.failure(
                budget
                    .used()
                    .saturating_add(budget.remaining())
                    .saturating_add(1),
            ));
        }
        Ok(())
    }
    fn ty(&mut self, ty: Type<'a>, depth: usize, budget: &Budget) -> Result<(), Diagnostic> {
        self.visit(depth, budget)?;
        let mut name = |name: &str| {
            if !ty.generics.iter().any(|g| g.name == name)
                && ty.calls.declarations.contains_key(name)
            {
                self.name(name);
            }
        };
        match ty.ty {
            ast::Type::Named(n) => name(&n.name),
            ast::Type::Applied(a) => {
                name(&a.name);
                for argument in &a.arguments {
                    self.ty(Type { ty: argument, ..ty }, depth + 1, budget)?;
                }
            }
            ast::Type::Function(f) => {
                for (_, argument) in &f.parameters {
                    self.ty(Type { ty: argument, ..ty }, depth + 1, budget)?;
                }
                self.ty(
                    Type {
                        ty: &f.result,
                        ..ty
                    },
                    depth + 1,
                    budget,
                )?;
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn inline(
        &mut self,
        form: &'a InlineType,
        calls: &'a Calls,
        depth: usize,
        budget: &Budget,
    ) -> Result<(), Diagnostic> {
        self.visit(depth, budget)?;
        match form {
            InlineType::Named {
                declaration,
                arguments,
                ..
            } => {
                if let Some(name) = calls
                    .linked_symbols
                    .as_ref()
                    .and_then(|s| s.spelling(declaration))
                {
                    self.name(name);
                }
                for t in arguments {
                    self.inline(t, calls, depth + 1, budget)?;
                }
            }
            InlineType::Function {
                parameters, result, ..
            } => {
                for p in parameters {
                    self.inline(&p.ty, calls, depth + 1, budget)?;
                }
                self.inline(result, calls, depth + 1, budget)?;
            }
            InlineType::Validated { value, .. } => self.inline(value, calls, depth + 1, budget)?,
            _ => {}
        }
        Ok(())
    }
    pub(super) fn row(&mut self, row: Row<'a>, budget: &Budget) -> Result<(), Diagnostic> {
        let mut result = Ok(());
        row.types(|ty| {
            if result.is_ok() {
                result = self.ty(ty, 0, budget);
            }
        });
        result?;
        if let Shape::Rule { subject, .. } = row.shape {
            self.inline(subject, row.calls, 0, budget)?;
        }
        Ok(())
    }
}
fn push<'a>(
    rows: &mut Vec<(Vec<u8>, Row<'a>)>,
    row: Row<'a>,
    budget: &mut Budget,
) -> Result<(), Diagnostic> {
    let key = budget.key(&row.key)?;
    rows.push((key, row));
    Ok(())
}

fn add_shape<'a>(
    shapes: &mut Vec<(&'a str, Row<'a>)>,
    package: &'a Package,
    calls: &'a Calls,
    name: &'a str,
    shape: Shape<'a>,
    include_origin: bool,
) -> Result<(), Diagnostic> {
    let origin = calls
        .declarations
        .get(name)
        .ok_or_else(|| failure(package, "The type needs its admitted declaration identity."))?;
    let origin_value = if include_origin {
        package.modules.get(&origin.key.module).map(|u| u.origin())
    } else {
        None
    };
    shapes.push((
        name,
        Row {
            key: Key::Existing(&origin.key),
            shape,
            calls,
            origin: origin_value,
        },
    ));
    Ok(())
}

pub(super) fn build(
    package: &Package,
    module: &ast::Module,
    calls: &Calls,
    concepts: &BTreeMap<String, InterfaceConcept>,
    rules: &[crate::elaboration::interface_concepts::InterfaceRule],
    budget: &mut Budget,
) -> Result<BTreeMap<ModuleIdentity, Value>, Diagnostic> {
    let symbols_start = budget.used();
    let mut symbols = budget.vector(calls.symbols.len())?;
    symbols.extend(
        calls
            .symbols
            .iter()
            .map(|((kind, name), origin)| (*kind, name.as_str(), origin)),
    );
    symbols.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(b.1)));
    let symbols_charge = budget.used() - symbols_start;
    let symbol = |kind: SymbolKind, name: &str| {
        symbols
            .binary_search_by(|(k, n, _)| k.cmp(&kind).then(n.cmp(&name)))
            .ok()
            .map(|i| symbols[i].2)
    };
    let shape_count = module.records.len() + module.variants.len() + module.aliases.len();
    let mut shapes = budget.vector(shape_count)?;
    for r in &module.records {
        add_shape(&mut shapes, package, calls, &r.name, Shape::Record(r), true)?;
    }
    for v in &module.variants {
        add_shape(
            &mut shapes,
            package,
            calls,
            &v.name,
            Shape::Variant(v),
            true,
        )?;
    }
    for a in &module.aliases {
        add_shape(&mut shapes, package, calls, &a.name, Shape::Alias(a), false)?;
    }
    shapes.sort_unstable_by_key(|(name, _)| *name);
    let mut result = BTreeMap::new();
    for (owner, unit) in &package.modules {
        let before = budget.used();
        let count = module.functions.len()
            + shape_count
            + module.rules.len()
            + module.nouns.len()
            + module.members.len();
        let mut declarations = budget.vector(count)?;
        let mut closure = Closure::new(&shapes, budget)?;
        for function in &module.functions {
            let Some(origin) = symbol(SymbolKind::Function, &function.name)
                .filter(|o| &o.key.module == owner && o.public)
            else {
                continue;
            };
            let row = Row {
                key: Key::Existing(&origin.key),
                shape: Shape::Function(function),
                calls,
                origin: None,
            };
            closure.row(row, budget)?;
            push(&mut declarations, row, budget)?;
        }
        for (name, row) in &shapes {
            if calls
                .declarations
                .get(*name)
                .is_some_and(|o| &o.key.module == owner && o.public)
            {
                closure.name(name);
                push(&mut declarations, *row, budget)?;
            }
        }
        for rule in &module.rules {
            let Some(origin) =
                symbol(SymbolKind::Rule, &rule.name).filter(|o| &o.key.module == owner && o.public)
            else {
                continue;
            };
            let checked = rules
                .binary_search_by(|r| r.key.cmp(&origin.key))
                .ok()
                .map(|index| &rules[index])
                .ok_or_else(|| {
                    failure(
                        package,
                        "The public rule needs its checked source contract.",
                    )
                })?;
            let row = Row {
                key: Key::Existing(&origin.key),
                shape: Shape::Rule {
                    subject: &checked.subject,
                    fingerprint: &checked.fingerprint,
                },
                calls,
                origin: None,
            };
            closure.row(row, budget)?;
            push(&mut declarations, row, budget)?;
        }
        let public = |prefix: &str, name: &str| {
            unit.ast
                .public
                .iter()
                .any(|p| p.strip_prefix(prefix).is_some_and(|p| p == name))
        };
        for noun in &module.nouns {
            if noun.span.file() == unit.source.file() && public("noun:", &noun.name) {
                let row = Row {
                    key: Key::Vocabulary {
                        owner,
                        kind: SymbolKind::Noun,
                        name: &noun.name,
                    },
                    shape: Shape::Noun(noun),
                    calls,
                    origin: None,
                };
                closure.row(row, budget)?;
                push(&mut declarations, row, budget)?;
            }
        }
        for members in &module.members {
            if members.span.file() == unit.source.file() && public("members:", &members.name) {
                let function = match &members.selector {
                    ast::MembersSelector::Function(name) => {
                        Some(symbol(SymbolKind::Function, name).ok_or_else(|| {
                            failure(
                                package,
                                "The members declaration needs its function identity.",
                            )
                        })?)
                    }
                    ast::MembersSelector::Field(_) => None,
                };
                let row = Row {
                    key: Key::Vocabulary {
                        owner,
                        kind: SymbolKind::Members,
                        name: &members.name,
                    },
                    shape: Shape::Members {
                        declaration: members,
                        function: function.map(|f| &f.key),
                    },
                    calls,
                    origin: None,
                };
                closure.row(row, budget)?;
                push(&mut declarations, row, budget)?;
            }
        }
        let mut next = 0;
        while next < closure.queue.len() {
            let i = closure.queue[next];
            next += 1;
            closure.row(shapes[i].1, budget)?;
            if let Some(concept) = concepts.get(shapes[i].0) {
                for dependency in &concept.dependencies {
                    closure.name(dependency);
                }
            }
        }
        let mut layouts = budget.vector(closure.queue.len())?;
        let mut reachable = budget.vector(closure.queue.len())?;
        for i in &closure.queue {
            push(&mut layouts, shapes[*i].1, budget)?;
            if let Some(concept) = concepts.get(shapes[*i].0) {
                reachable.push(concept);
            }
        }
        declarations.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        layouts.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        reachable.sort_unstable_by(|a, b| a.sort_key.cmp(&b.sort_key));
        let view = views::Interface {
            version: 3,
            module: owner,
            declarations: views::Rows(&declarations),
            reachable_layouts: views::Rows(&layouts),
            concepts: views::Concepts(&reachable),
        };
        let output_start = budget.used();
        let value = budget.value(&view)?;
        let owner = budget.owner(owner)?;
        let output_charge = budget.used() - output_start;
        result.insert(owner, value);
        drop(reachable);
        drop(layouts);
        drop(declarations);
        drop(closure);
        budget.release(budget.used() - before - output_charge);
    }
    drop(shapes);
    budget.release(shape_count * size_of::<(&str, Row<'_>)>());
    drop(symbols);
    budget.release(symbols_charge);
    Ok(result)
}
