use super::*;
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Part {
    Literal(Range<usize>),
    Group(usize),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReplacementIssue {
    pub case: usize,
    pub range: Range<usize>,
}
#[derive(Debug)]
pub(crate) struct Replacement {
    pub parts: Vec<Part>,
    pub captures: bool,
    pub charge: usize,
}
impl Replacement {
    fn scan(
        template: &str,
        program: &Program,
        work: &mut Work<'_, '_>,
        mut emit: impl FnMut(Part),
    ) -> Result<Result<(), ReplacementIssue>, RuntimeError> {
        work.poll()?;
        let bytes = template.as_bytes();
        let mut at = 0;
        let mut literal = 0;
        while at < bytes.len() {
            work.ticks(1)?;
            if bytes[at] != b'$' {
                at += 1;
                continue;
            }
            if literal < at {
                emit(Part::Literal(literal..at));
            }
            let start = at;
            match bytes.get(at + 1) {
                Some(b'$') => {
                    work.ticks(1)?;
                    emit(Part::Literal(at..at + 1));
                    at += 2;
                }
                Some(b'{') => {
                    work.ticks(1)?;
                    at += 2;
                    let hole_start = at;
                    let mut number = Some(0usize);
                    let mut digits = true;
                    let mut identifier = true;
                    while at < bytes.len() && bytes[at] != b'}' {
                        work.ticks(1)?;
                        let c = bytes[at];
                        digits &= c.is_ascii_digit();
                        identifier &= c == b'_'
                            || c.is_ascii_alphabetic()
                            || (at > hole_start && c.is_ascii_digit());
                        number = if c.is_ascii_digit() {
                            number.and_then(|n| n.checked_mul(10)?.checked_add((c - b'0') as usize))
                        } else {
                            None
                        };
                        at += 1;
                    }
                    if at == bytes.len() {
                        return Ok(Err(ReplacementIssue {
                            case: 1,
                            range: start..at,
                        }));
                    }
                    work.ticks(1)?;
                    let hole = &template[hole_start..at];
                    let group = if digits && !hole.is_empty() {
                        number.filter(|n| *n < program.groups())
                    } else if identifier && !hole.is_empty() {
                        program
                            .names
                            .iter()
                            .position(|n| n.as_deref() == Some(hole))
                    } else {
                        return Ok(Err(ReplacementIssue {
                            case: 2,
                            range: start..at + 1,
                        }));
                    };
                    let Some(group) = group else {
                        return Ok(Err(ReplacementIssue {
                            case: 3,
                            range: start..at + 1,
                        }));
                    };
                    emit(Part::Group(group));
                    at += 1;
                }
                _ => {
                    return Ok(Err(ReplacementIssue {
                        case: 0,
                        range: start..start + 1,
                    }));
                }
            }
            literal = at;
        }
        if literal < bytes.len() {
            emit(Part::Literal(literal..bytes.len()));
        }
        Ok(Ok(()))
    }
    pub fn compile(
        template: &str,
        program: &Program,
        work: &mut Work<'_, '_>,
    ) -> Result<Result<Self, ReplacementIssue>, RuntimeError> {
        let mut count = 0;
        if let Err(issue) = Self::scan(template, program, work, |_| count += 1)? {
            return Ok(Err(issue));
        }
        // Exact final capacity avoids moving growth and its simultaneous old buffer.
        let mut parts = work.memory.vector(count)?;
        let mut captures = false;
        Self::scan(template, program, work, |part| {
            captures |= matches!(part,Part::Group(g) if g!=0);
            parts.push(part);
        })?
        .map_err(|_| RuntimeError::InvalidKind)?;
        let charge = 80 + size_of::<Self>() + parts.capacity() * size_of::<Part>();
        Ok(Ok(Self {
            parts,
            captures,
            charge,
        }))
    }
}
