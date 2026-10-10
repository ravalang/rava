//! Coverage of nested patterns (Design 117): the pattern-matrix usefulness
//! check over a `when`'s unguarded arms, with a witness for the first value
//! that no arm matches.
use super::*;
use diagnostics::Witness;

/// The rows times columns one `when` may examine. A larger check is refused
/// rather than run; it bounds the exponential worst case of nested matrices.
const MAX_WORK: usize = 1_000_000;

/// A checked pattern as coverage sees it: any value, or one constructor of
/// the position's type with the patterns at its own positions.
#[derive(Clone)]
pub(super) enum Space {
    Any,
    Ctor(String, Vec<Space>),
}

struct Constructor {
    key: String,
    name: String,
    arguments: Vec<Ty>,
}

/// Whether a pattern written at the top of an arm nests one that can fail.
pub(super) fn nested_refutable(pattern: &ast::Pattern) -> bool {
    match &pattern.kind {
        ast::PatternKind::Constructor(constructor) => constructor
            .payload
            .as_deref()
            .is_some_and(ast::Pattern::refutable),
        ast::PatternKind::Pair { left, right } => left.refutable() || right.refutable(),
        _ => false,
    }
}

fn specialize(rows: &[Vec<Space>], key: &str, arity: usize) -> Vec<Vec<Space>> {
    rows.iter()
        .filter_map(|row| {
            let (first, rest) = row.split_first()?;
            let mut out = match first {
                Space::Ctor(other, arguments) if other == key => arguments.clone(),
                Space::Ctor(..) => return None,
                Space::Any => vec![Space::Any; arity],
            };
            out.extend(rest.iter().cloned());
            Some(out)
        })
        .collect()
}

impl Checker<'_> {
    pub(super) fn space(pattern: &Pattern) -> Result<Space, Diagnostic> {
        Ok(match pattern {
            Pattern::Any(_) | Pattern::Bind(_) | Pattern::Fields(..) => Space::Any,
            Pattern::Literal(value) => Space::Ctor(literal_pattern_key(value)?, Vec::new()),
            Pattern::Case { case, payload, .. } => Space::Ctor(
                format!("case:{case}"),
                match payload {
                    Some(payload) => vec![Self::space(payload)?],
                    None => Vec::new(),
                },
            ),
            Pattern::Cons { .. } => Space::Ctor("case:1".into(), vec![Space::Any]),
            Pattern::Pair { left, right, .. } => {
                Space::Ctor("pair".into(), vec![Self::space(left)?, Self::space(right)?])
            }
        })
    }

    /// Every constructor of `ty`, or `None` when its values are not a finite
    /// set of constructors (numbers, strings, records and opaque types).
    fn constructors(&self, ty: &Ty, span: Span) -> Result<Option<Vec<Constructor>>, Diagnostic> {
        let ty = self.solver.resolve_checked(ty, span)?;
        let constructor = |key: &str, name: &str, arguments: Vec<Ty>| Constructor {
            key: key.into(),
            name: name.into(),
            arguments,
        };
        Ok(match &ty {
            Ty::Bool => Some(vec![
                constructor("bool:true", "true", Vec::new()),
                constructor("bool:false", "false", Vec::new()),
            ]),
            Ty::Unit => Some(vec![constructor("unit", "()", Vec::new())]),
            Ty::Named(name, arguments) if name == "Pair" && arguments.len() == 2 => {
                Some(vec![constructor("pair", "pair", arguments.clone())])
            }
            Ty::Named(..) => self.source_cases(&ty, span).ok().map(|cases| {
                cases
                    .into_iter()
                    .enumerate()
                    .map(|(index, (name, payload))| {
                        constructor(
                            &format!("case:{index}"),
                            &name,
                            payload.into_iter().collect(),
                        )
                    })
                    .collect()
            }),
            _ => None,
        })
    }

    /// A value of the column types `types` that `query` matches and no row
    /// does, as one witness per column, or `None` when the rows cover it.
    pub(super) fn useful(
        &self,
        rows: &[Vec<Space>],
        query: &[Space],
        types: &[Ty],
        work: &mut usize,
        span: Span,
    ) -> Result<Option<Vec<Witness>>, Diagnostic> {
        *work = work.saturating_add(rows.len().saturating_add(1));
        if *work > MAX_WORK {
            return Err(type_diagnostics::limit(
                "pattern coverage steps",
                MAX_WORK,
                *work,
                "R023",
                span,
            ));
        }
        let (Some((head, rest)), Some((ty, rest_types))) =
            (query.split_first(), types.split_first())
        else {
            return Ok(rows.is_empty().then(Vec::new));
        };
        match head {
            Space::Ctor(key, arguments) => {
                let constructors = self.constructors(ty, span)?;
                let found = constructors
                    .as_ref()
                    .and_then(|all| all.iter().find(|c| &c.key == key));
                let argument_types = match found {
                    Some(c) if c.arguments.len() == arguments.len() => c.arguments.clone(),
                    _ => vec![Ty::Never; arguments.len()],
                };
                let name = found.map_or_else(|| key.clone(), |c| c.name.clone());
                let rows = specialize(rows, key, arguments.len());
                let query = arguments.iter().chain(rest).cloned().collect::<Vec<_>>();
                let types = argument_types
                    .into_iter()
                    .chain(rest_types.iter().cloned())
                    .collect::<Vec<_>>();
                Ok(self
                    .useful(&rows, &query, &types, work, span)?
                    .map(|witness| rebuild(key, &name, arguments.len(), witness)))
            }
            Space::Any => {
                let used = rows
                    .iter()
                    .filter_map(|row| match row.first() {
                        Some(Space::Ctor(key, _)) => Some(key.clone()),
                        _ => None,
                    })
                    .collect::<BTreeSet<_>>();
                let constructors = self.constructors(ty, span)?;
                if let Some(all) = &constructors
                    && !all.is_empty()
                    && all.iter().all(|c| used.contains(&c.key))
                {
                    for c in all {
                        let rows = specialize(rows, &c.key, c.arguments.len());
                        let query = std::iter::repeat_n(Space::Any, c.arguments.len())
                            .chain(rest.iter().cloned())
                            .collect::<Vec<_>>();
                        let types = c
                            .arguments
                            .iter()
                            .chain(rest_types)
                            .cloned()
                            .collect::<Vec<_>>();
                        if let Some(witness) = self.useful(&rows, &query, &types, work, span)? {
                            return Ok(Some(rebuild(&c.key, &c.name, c.arguments.len(), witness)));
                        }
                    }
                    return Ok(None);
                }
                let rows = rows
                    .iter()
                    .filter(|row| matches!(row.first(), Some(Space::Any)))
                    .map(|row| row[1..].to_vec())
                    .collect::<Vec<_>>();
                Ok(self
                    .useful(&rows, rest, rest_types, work, span)?
                    .map(|mut witness| {
                        let missing = constructors
                            .as_ref()
                            .and_then(|all| all.iter().find(|c| !used.contains(&c.key)));
                        witness.insert(
                            0,
                            match missing {
                                Some(c) => Witness::Ctor {
                                    key: c.key.clone(),
                                    name: c.name.clone(),
                                    arguments: vec![Witness::Any; c.arguments.len()],
                                },
                                None => Witness::Any,
                            },
                        );
                        witness
                    }))
            }
        }
    }

    /// The top-level alternatives of `subject` that the rows cover whole.
    pub(super) fn covered_keys(
        &self,
        rows: &[Vec<Space>],
        subject: &Ty,
        work: &mut usize,
        span: Span,
    ) -> Result<BTreeSet<String>, Diagnostic> {
        let mut covered = BTreeSet::new();
        if let Some(all) = self.constructors(subject, span)? {
            for c in all {
                let query = Space::Ctor(c.key.clone(), vec![Space::Any; c.arguments.len()]);
                if self
                    .useful(rows, &[query], std::slice::from_ref(subject), work, span)?
                    .is_none()
                {
                    covered.insert(c.key);
                }
            }
        }
        Ok(covered)
    }
}

fn rebuild(key: &str, name: &str, arity: usize, mut witness: Vec<Witness>) -> Vec<Witness> {
    let rest = witness.split_off(arity.min(witness.len()));
    let mut out = vec![Witness::Ctor {
        key: key.into(),
        name: name.into(),
        arguments: witness,
    }];
    out.extend(rest);
    out
}
