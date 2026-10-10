//! The complete admitted form bounds equality without another owned projection.
use super::*;
use std::slice;

enum Frame<'a> {
    Pair(&'a Ty, &'a InlineType, usize),
    Arguments(slice::Iter<'a, Ty>, slice::Iter<'a, InlineType>, usize),
    Parameters(
        slice::Iter<'a, (String, Ty)>,
        slice::Iter<'a, InlineParameter>,
        usize,
    ),
}
const FRAMES: usize = 3 * MAX_TYPE_DEPTH + 3;

impl Projector<'_, '_, '_, '_, '_> {
    pub(super) fn equal(&mut self, value: &Ty, expected: &InlineType) -> Result<bool, Diagnostic> {
        let mut frames: [Option<Frame<'_>>; FRAMES] = [const { None }; FRAMES];
        frames[0] = Some(Frame::Pair(value, expected, 0));
        let mut length = 1;
        loop {
            (self.charge)(4)?;
            if length == 0 {
                return Ok(true);
            }
            length -= 1;
            match frames[length].take().expect("bounded receiving comparison") {
                Frame::Arguments(mut actual, mut expected, depth) => {
                    if let Some(value) = actual.next() {
                        let expected_value = expected.next().expect("equal receiving arities");
                        frames[length] = Some(Frame::Arguments(actual, expected, depth));
                        frames[length + 1] = Some(Frame::Pair(value, expected_value, depth));
                        length += 2;
                    }
                }
                Frame::Parameters(mut actual, mut expected, depth) => {
                    if let Some((label, value)) = actual.next() {
                        let expected_value = expected.next().expect("equal function arities");
                        if compare(label, &expected_value.label, self.charge)? != Ordering::Equal {
                            return Ok(false);
                        }
                        frames[length] = Some(Frame::Parameters(actual, expected, depth));
                        frames[length + 1] = Some(Frame::Pair(value, &expected_value.ty, depth));
                        length += 2;
                    }
                }
                Frame::Pair(value, expected, depth) => {
                    self.node(depth)?;
                    (self.charge)(1)?;
                    let scalar = match value {
                        Ty::Int => Some("Int"),
                        Ty::Number => Some("Number"),
                        Ty::String => Some("String"),
                        Ty::Bool => Some("Bool"),
                        Ty::Unit => Some("Unit"),
                        Ty::Never => Some("Never"),
                        _ => None,
                    };
                    if let Some(name) = scalar {
                        if !self.core_key_equal(expected, name, SymbolKind::Builtin, false, 0)? {
                            return Ok(false);
                        }
                        continue;
                    }
                    match (value, expected) {
                        (Ty::Rigid { id, name }, InlineType::Parameter { owner, ordinal }) => {
                            let rigid = self.rigid(*id)?;
                            if compare(name, &rigid.name, self.charge)? != Ordering::Equal {
                                return Ok(false);
                            }
                            let mut position = None;
                            for (index, parameter) in self.parameters.iter().enumerate() {
                                (self.charge)(2)?;
                                if parameter == id {
                                    position = Some(index);
                                    break;
                                }
                            }
                            (self.charge)(1)?;
                            if position != Some(*ordinal)
                                || key_compare(self.owner, owner, self.charge)? != Ordering::Equal
                            {
                                return Ok(false);
                            }
                        }
                        (
                            Ty::Function(parameters, result, flags),
                            InlineType::Function {
                                parameters: expected_parameters,
                                result: expected_result,
                                effects: expected_effects,
                            },
                        ) => {
                            (self.charge)(4)?;
                            if parameters.len() > rava_core::MAX_PARAMETERS
                                || parameters.len() != expected_parameters.len()
                                || !self.effects_equal(*flags, expected_effects)?
                            {
                                return Ok(false);
                            }
                            frames[length] = Some(Frame::Pair(result, expected_result, depth + 1));
                            frames[length + 1] = Some(Frame::Parameters(
                                parameters.iter(),
                                expected_parameters.iter(),
                                depth + 1,
                            ));
                            length += 2;
                        }
                        (Ty::Named(name, arguments), expected) => {
                            (self.charge)("$Validated:".len() + 3)?;
                            if let Some(name) = name.strip_prefix("$Validated:") {
                                let InlineType::Validated {
                                    value,
                                    rule: expected_rule,
                                    fingerprint,
                                } = expected
                                else {
                                    return Ok(false);
                                };
                                (self.charge)(1)?;
                                if arguments.len() != 1 {
                                    return Ok(false);
                                }
                                let rule = self.rule(name)?;
                                if key_compare(rule.key, expected_rule, self.charge)?
                                    != Ordering::Equal
                                    || compare(rule.fingerprint, fingerprint, self.charge)?
                                        != Ordering::Equal
                                {
                                    return Ok(false);
                                }
                                frames[length] = Some(Frame::Pair(&arguments[0], value, depth + 1));
                                length += 1;
                            } else {
                                let InlineType::Named {
                                    declaration,
                                    arguments: expected_arguments,
                                    opaque,
                                } = expected
                                else {
                                    return Ok(false);
                                };
                                (self.charge)(2)?;
                                if arguments.len() != expected_arguments.len() {
                                    return Ok(false);
                                }
                                let same = if let Some(nominal) = self.nominal(name)? {
                                    (self.charge)(2)?;
                                    arguments.len() == nominal.arity
                                        && *opaque == nominal.opaque
                                        && key_compare(nominal.key, declaration, self.charge)?
                                            == Ordering::Equal
                                } else {
                                    self.core_named_equal(expected, name, arguments.len())?
                                };
                                if !same {
                                    return Ok(false);
                                }
                                frames[length] = Some(Frame::Arguments(
                                    arguments.iter(),
                                    expected_arguments.iter(),
                                    depth + 1,
                                ));
                                length += 1;
                            }
                        }
                        _ => return Ok(false),
                    }
                }
            }
        }
    }
    fn core_named_equal(
        &mut self,
        expected: &InlineType,
        name: &str,
        arguments: usize,
    ) -> Result<bool, Diagnostic> {
        let Some(facts) = core_facts_with_work(name, &mut |count| (self.charge)(count))? else {
            return Ok(false);
        };
        (self.charge)(1)?;
        if arguments != facts.arity {
            return Ok(false);
        }
        self.core_key_equal(expected, name, facts.kind, facts.opaque, facts.arity)
    }
    fn core_key_equal(
        &mut self,
        expected: &InlineType,
        name: &str,
        kind: SymbolKind,
        hidden: bool,
        arity: usize,
    ) -> Result<bool, Diagnostic> {
        (self.charge)(7)?;
        let InlineType::Named {
            declaration,
            arguments,
            opaque,
        } = expected
        else {
            return Ok(false);
        };
        let ModuleIdentity::Core { catalog_digest } = &declaration.module else {
            return Ok(false);
        };
        Ok(declaration.kind == kind
            && declaration.name.len() == 1
            && arguments.len() == arity
            && *opaque == hidden
            && compare(
                catalog_digest,
                rava_stdlib::CORE_CATALOG_DIGEST,
                self.charge,
            )? == Ordering::Equal
            && compare(&declaration.name[0], name, self.charge)? == Ordering::Equal)
    }
    fn effects_equal(&mut self, flags: u16, expected: &[String]) -> Result<bool, Diagnostic> {
        (self.charge)(3)?;
        if flags & !0xff != 0 || flags.count_ones() as usize != expected.len() {
            return Ok(false);
        }
        let mut names = [""; rava_core::EFFECT_NAMES.len()];
        let mut count = 0;
        for (index, name) in rava_core::EFFECT_NAMES.iter().enumerate() {
            (self.charge)(2)?;
            if flags & (1 << index) != 0 {
                names[count] = *name;
                count += 1;
            }
        }
        sort(&mut names[..count], self.charge, |left, right, charge| {
            compare(left, right, charge)
        })?;
        for (name, expected) in names[..count].iter().zip(expected) {
            (self.charge)(1)?;
            if compare(name, expected, self.charge)? != Ordering::Equal {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn key_compare(
    left: &SymbolKey,
    right: &SymbolKey,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Ordering, Diagnostic> {
    LinkedSymbols::compare_key_with_work(left, right, &mut |count| charge(count))
}

type Workspace<'a> = (
    [Option<Frame<'a>>; FRAMES],
    Frame<'a>,
    Projector<'a, 'a, 'a, 'a, 'a>,
    [&'a str; rava_core::EFFECT_NAMES.len()],
    Option<Nominal<'a>>,
    Rule<'a>,
    &'a ReceivingRigid,
    [&'a SymbolKey; 2],
    [usize; 12],
    Span,
    Result<bool, Diagnostic>,
);
pub(super) fn workspace_bytes() -> usize {
    size_of::<Workspace<'_>>()
        + SORT_WORKSPACE
        + LinkedSymbols::query_work_metadata_bytes()
        + core_facts_workspace_bytes()
}
