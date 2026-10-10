use super::*;

#[derive(Clone, Copy)]
enum Recipe<'a> {
    Checked {
        value: &'a Ty,
        parameters: &'a [usize],
        arguments: &'a [Ty],
    },
    Nominal(&'a str),
    Fixed {
        value: &'static RecipeDefinition,
        arguments: &'a [Ty],
        root: ShapeRoot<'a>,
    },
    Pattern {
        text: &'a str,
        parameters: &'static [&'static str],
        arguments: &'a [Ty],
        depth: usize,
    },
}
#[derive(Clone, Copy)]
pub(in crate::elaboration) struct TypeRecipe<'a> {
    recipe: Recipe<'a>,
    at: Span,
}
pub(in crate::elaboration) enum RecipeNode<'a> {
    Scalar(ShapeScalar),
    Var(usize),
    Rigid {
        id: usize,
        name: &'a str,
    },
    /// Actuals are interpreted under caller authority, without this environment.
    Argument {
        #[cfg(test)]
        ordinal: usize,
        value: &'a Ty,
    },
    Named {
        name: &'a str,
        arguments: RecipeArguments<'a>,
    },
    Function {
        parameters: RecipeParameters<'a>,
        result: TypeRecipe<'a>,
        effects: u16,
    },
}

#[derive(Clone, Copy)]
enum Arguments<'a> {
    Checked {
        values: &'a [Ty],
        parameters: &'a [usize],
        arguments: &'a [Ty],
    },
    Fixed {
        values: &'static [RecipeDefinition],
        arguments: &'a [Ty],
        root: ShapeRoot<'a>,
    },
    Pattern(pattern::Children<'a>),
}
pub(in crate::elaboration) struct RecipeArguments<'a> {
    values: Arguments<'a>,
    index: usize,
    at: Span,
}
#[derive(Clone, Copy)]
enum Parameters<'a> {
    Checked {
        values: &'a [(String, Ty)],
        parameters: &'a [usize],
        arguments: &'a [Ty],
    },
    Fixed {
        values: &'static [(&'static str, RecipeDefinition)],
        arguments: &'a [Ty],
        root: ShapeRoot<'a>,
    },
}
pub(in crate::elaboration) struct RecipeParameters<'a> {
    values: Parameters<'a>,
    index: usize,
    at: Span,
}
impl<'a> TypeRecipe<'a> {
    pub(super) fn root(root: ShapeRoot<'a>, at: Span) -> Self {
        match root {
            ShapeRoot::Type(value) => Self::checked(value, &[], &[], at),
            ShapeRoot::Nominal(name) => Self {
                recipe: Recipe::Nominal(name),
                at,
            },
        }
    }

    pub(super) fn checked(
        value: &'a Ty,
        parameters: &'a [usize],
        arguments: &'a [Ty],
        at: Span,
    ) -> Self {
        Self {
            recipe: Recipe::Checked {
                value,
                parameters,
                arguments,
            },
            at,
        }
    }
    pub(super) fn fixed(
        value: &'static RecipeDefinition,
        arguments: &'a [Ty],
        root: ShapeRoot<'a>,
        at: Span,
    ) -> Self {
        Self {
            recipe: Recipe::Fixed {
                value,
                arguments,
                root,
            },
            at,
        }
    }
    pub(super) fn pattern(
        text: &'a str,
        parameters: &'static [&'static str],
        arguments: &'a [Ty],
        at: Span,
    ) -> Self {
        Self::nested_pattern(text, parameters, arguments, 0, at)
    }
    pub(super) fn nested_pattern(
        text: &'a str,
        parameters: &'static [&'static str],
        arguments: &'a [Ty],
        depth: usize,
        at: Span,
    ) -> Self {
        Self {
            recipe: Recipe::Pattern {
                text,
                parameters,
                arguments,
                depth,
            },
            at,
        }
    }
    pub(in crate::elaboration) fn node_with_work(
        self,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<RecipeNode<'a>, Diagnostic> {
        charge(5)?;
        match self.recipe {
            Recipe::Nominal(name) => {
                charge(2)?;
                Ok(RecipeNode::Named {
                    name,
                    arguments: RecipeArguments {
                        values: Arguments::Checked {
                            values: &[],
                            parameters: &[],
                            arguments: &[],
                        },
                        index: 0,
                        at: self.at,
                    },
                })
            }
            Recipe::Checked {
                value,
                parameters,
                arguments,
            } => {
                charge(2)?;
                if parameters.len() != arguments.len() {
                    return Err(invalid(
                        self.at,
                        "Checked nominal arguments must match their complete parameter inventory.",
                    ));
                }
                if let Ty::Rigid { id, .. } = value {
                    for (ordinal, parameter) in parameters.iter().enumerate() {
                        charge(3)?;
                        if parameter == id {
                            charge(2)?;
                            return Ok(RecipeNode::Argument {
                                #[cfg(test)]
                                ordinal,
                                value: &arguments[ordinal],
                            });
                        }
                    }
                }
                Ok(match value {
                    Ty::Int => RecipeNode::Scalar(ShapeScalar::Int),
                    Ty::Number => RecipeNode::Scalar(ShapeScalar::Number),
                    Ty::String => RecipeNode::Scalar(ShapeScalar::String),
                    Ty::Bool => RecipeNode::Scalar(ShapeScalar::Bool),
                    Ty::Unit => RecipeNode::Scalar(ShapeScalar::Unit),
                    Ty::Never => RecipeNode::Scalar(ShapeScalar::Never),
                    Ty::Var(id) => RecipeNode::Var(*id),
                    Ty::Rigid { id, name } => RecipeNode::Rigid { id: *id, name },
                    Ty::Named(name, values) => RecipeNode::Named {
                        name,
                        arguments: RecipeArguments {
                            values: Arguments::Checked {
                                values,
                                parameters,
                                arguments,
                            },
                            index: 0,
                            at: self.at,
                        },
                    },
                    Ty::Function(values, result, effects) => {
                        charge(3)?;
                        if values.len() > rava_core::MAX_PARAMETERS
                            || *effects & !rava_core::KNOWN_EFFECT_BITS != 0
                        {
                            return Err(invalid(
                                self.at,
                                "A checked function recipe keeps its finite parameter inventory and registered effects.",
                            ));
                        }
                        RecipeNode::Function {
                            parameters: RecipeParameters {
                                values: Parameters::Checked {
                                    values,
                                    parameters,
                                    arguments,
                                },
                                index: 0,
                                at: self.at,
                            },
                            result: Self::checked(result, parameters, arguments, self.at),
                            effects: *effects,
                        }
                    }
                })
            }
            Recipe::Fixed {
                value,
                arguments,
                root,
            } => Ok(match value {
                RecipeDefinition::Scalar(scalar) => RecipeNode::Scalar(*scalar),
                RecipeDefinition::Argument(ordinal) => {
                    charge(2)?;
                    let value = arguments.get(*ordinal).ok_or_else(|| {
                        invalid(
                            self.at,
                            "The fixed recipe requires its checked argument ordinal.",
                        )
                    })?;
                    RecipeNode::Argument {
                        #[cfg(test)]
                        ordinal: *ordinal,
                        value,
                    }
                }
                RecipeDefinition::Root => {
                    charge(2)?;
                    return Self::root(root, self.at).node_with_work(charge);
                }
                RecipeDefinition::Named(name, values) => RecipeNode::Named {
                    name,
                    arguments: RecipeArguments {
                        values: Arguments::Fixed {
                            values,
                            arguments,
                            root,
                        },
                        index: 0,
                        at: self.at,
                    },
                },
                RecipeDefinition::Function(values, result, effects) => RecipeNode::Function {
                    parameters: RecipeParameters {
                        values: Parameters::Fixed {
                            values,
                            arguments,
                            root,
                        },
                        index: 0,
                        at: self.at,
                    },
                    result: Self::fixed(result, arguments, root, self.at),
                    effects: *effects,
                },
            }),
            Recipe::Pattern {
                text,
                parameters,
                arguments,
                depth,
            } => {
                let parsed = pattern::parse(text, depth, self.at, charge)?;
                charge(2)?;
                if parameters.len() != arguments.len() {
                    return Err(invalid(
                        self.at,
                        "Resource arguments must match the complete catalog parameter inventory.",
                    ));
                }
                for (ordinal, parameter) in parameters.iter().enumerate() {
                    charge(2)?;
                    if query::text_equal(parameter, parsed.name, charge)? {
                        if parsed.body.is_some() {
                            return Err(invalid(
                                self.at,
                                "A resource generic recipe is a single argument ordinal.",
                            ));
                        }
                        charge(2)?;
                        return Ok(RecipeNode::Argument {
                            #[cfg(test)]
                            ordinal,
                            value: &arguments[ordinal],
                        });
                    }
                }
                let scalar = pattern_scalar(parsed.name, charge)?;
                if let Some(scalar) = scalar {
                    if parsed.body.is_some() {
                        return Err(invalid(
                            self.at,
                            "Scalar resource recipes have no arguments.",
                        ));
                    }
                    return Ok(RecipeNode::Scalar(scalar));
                }
                let mut carrier = None;
                for candidate in rava_core::standard::CARRIERS {
                    if query::text_equal(parsed.name, candidate.public, charge)? {
                        carrier = Some(candidate);
                        break;
                    }
                }
                let name = if let Some(carrier) = carrier {
                    if parsed.body.is_some() {
                        return Err(invalid(
                            self.at,
                            "A compiled bundled carrier has no arguments.",
                        ));
                    }
                    crate::standard_intrinsics::kernel_binding(carrier)
                } else {
                    parsed.name
                };
                Ok(RecipeNode::Named {
                    name,
                    arguments: RecipeArguments {
                        values: Arguments::Pattern(pattern::Children::new(
                            parsed.body.unwrap_or(""),
                            parameters,
                            arguments,
                            depth + 1,
                        )),
                        index: 0,
                        at: self.at,
                    },
                })
            }
        }
    }
}
impl<'a> RecipeArguments<'a> {
    /// Observes exactly next(None), without consuming or interpreting a child.
    pub(in crate::elaboration) fn is_empty_with_work(
        &self,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<bool, Diagnostic> {
        charge(4)?;
        let empty = match &self.values {
            Arguments::Checked { values, .. } => values.get(self.index).is_none(),
            Arguments::Fixed { values, .. } => values.get(self.index).is_none(),
            Arguments::Pattern(values) => return values.is_empty_with_work(charge),
        };
        charge(2)?;
        Ok(empty)
    }

    pub(in crate::elaboration) fn next_with_work(
        &mut self,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<TypeRecipe<'a>>, Diagnostic> {
        charge(4)?;
        let value = match self.values {
            Arguments::Checked {
                values,
                parameters,
                arguments,
            } => values
                .get(self.index)
                .map(|value| TypeRecipe::checked(value, parameters, arguments, self.at)),
            Arguments::Fixed {
                values,
                arguments,
                root,
            } => values
                .get(self.index)
                .map(|value| TypeRecipe::fixed(value, arguments, root, self.at)),
            Arguments::Pattern(ref mut values) => return values.next(self.at, charge),
        };
        charge(2)?;
        if value.is_some() {
            self.index += 1;
        }
        Ok(value)
    }
}
impl<'a> RecipeParameters<'a> {
    pub(in crate::elaboration) fn next_with_work(
        &mut self,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<(&'a str, TypeRecipe<'a>)>, Diagnostic> {
        charge(4)?;
        let value = match self.values {
            Parameters::Checked {
                values,
                parameters,
                arguments,
            } => values.get(self.index).map(|(label, value)| {
                (
                    label.as_str(),
                    TypeRecipe::checked(value, parameters, arguments, self.at),
                )
            }),
            Parameters::Fixed {
                values,
                arguments,
                root,
            } => values
                .get(self.index)
                .map(|(label, value)| (*label, TypeRecipe::fixed(value, arguments, root, self.at))),
        };
        charge(2)?;
        if value.is_some() {
            self.index += 1;
        }
        Ok(value)
    }
}

// Length and first-byte discrimination select at most one exact scalar spelling.
// Every discriminator and compared byte is admitted before it is inspected.
fn pattern_scalar(
    name: &str,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<ShapeScalar>, Diagnostic> {
    charge(2)?;
    let candidate = match name.len() {
        3 => Some(("Int", ShapeScalar::Int)),
        4 => {
            charge(2)?;
            match name.as_bytes()[0] {
                b'B' => Some(("Bool", ShapeScalar::Bool)),
                b'U' => Some(("Unit", ShapeScalar::Unit)),
                _ => None,
            }
        }
        6 => {
            charge(2)?;
            match name.as_bytes()[0] {
                b'N' => Some(("Number", ShapeScalar::Number)),
                b'S' => Some(("String", ShapeScalar::String)),
                _ => None,
            }
        }
        _ => None,
    };
    let Some((spelling, scalar)) = candidate else {
        return Ok(None);
    };
    let matches = query::text_equal(name, spelling, charge)?;
    charge(2)?;
    Ok(matches.then_some(scalar))
}

type ScalarSelectorWorkspace<'a> = (
    [&'a str; 2],
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    usize,
    u8,
    bool,
    Option<(&'static str, ShapeScalar)>,
    Option<ShapeScalar>,
    ShapeScalar,
    (&'static str, ShapeScalar),
    [&'a [u8]; 2],
    Option<(&'a u8, &'a u8)>,
    Result<(), Diagnostic>,
    std::iter::Zip<std::slice::Iter<'a, u8>, std::slice::Iter<'a, u8>>,
    [std::slice::Iter<'a, u8>; 2],
    [&'a u8; 2],
    Result<bool, Diagnostic>,
    Result<Option<ShapeScalar>, Diagnostic>,
);
pub(super) fn scalar_selector_workspace_bytes() -> usize {
    size_of::<ScalarSelectorWorkspace<'_>>()
}

#[cfg(test)]
mod scalar_tests;

#[cfg(test)]
mod borrowed_tests;
