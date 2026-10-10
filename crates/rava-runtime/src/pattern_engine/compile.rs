use super::*;
use regex_automata::nfa::thompson::WhichCaptures;
use regex_syntax::ast::{self, Ast, ClassSet, ClassSetItem, Flag, FlagsItemKind, GroupKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Issue {
    Unsupported {
        construct: usize,
        range: Range<usize>,
    },
    Malformed {
        part: usize,
        range: Range<usize>,
    },
    TooDeep {
        at: usize,
    },
    TooManyGroups {
        at: usize,
    },
    TooLong {
        requested: usize,
    },
    TooLarge {
        bound: usize,
    },
}
fn range(span: &ast::Span) -> Range<usize> {
    span.start.offset..span.end.offset
}
fn syntax_error(error: regex_syntax::ast::Error) -> Issue {
    use ast::ErrorKind::*;
    let range = range(error.span());
    let part = match error.kind() {
        UnsupportedBackreference => {
            return Issue::Unsupported {
                construct: 0,
                range,
            };
        }
        UnsupportedLookAround => {
            return Issue::Unsupported {
                construct: 1,
                range,
            };
        }
        NestLimitExceeded(_) => return Issue::TooDeep { at: range.start },
        CaptureLimitExceeded => return Issue::TooManyGroups { at: range.start },
        ClassUnclosed | ClassEscapeInvalid | ClassRangeInvalid | ClassRangeLiteral
        | UnicodeClassInvalid => 1,
        GroupUnclosed | GroupUnopened | GroupNameUnexpectedEof => 3,
        GroupNameEmpty | GroupNameInvalid | GroupNameDuplicate { .. } => 4,
        RepetitionMissing
        | RepetitionCountInvalid
        | RepetitionCountDecimalEmpty
        | RepetitionCountUnclosed
        | DecimalEmpty
        | DecimalInvalid
        | SpecialWordOrRepetitionUnexpectedEof => 5,
        FlagUnrecognized
        | FlagDanglingNegation
        | FlagDuplicate { .. }
        | FlagRepeatedNegation { .. }
        | FlagUnexpectedEof => 6,
        SpecialWordBoundaryUnclosed | SpecialWordBoundaryUnrecognized => 7,
        _ => 0,
    };
    Issue::Malformed { part, range }
}
fn flags(flags: &ast::Flags) -> Result<(), Issue> {
    for flag in &flags.items {
        if let FlagsItemKind::Flag(value) = flag.kind {
            let construct = match value {
                Flag::Unicode => 2,
                Flag::CRLF => 3,
                _ => continue,
            };
            return Err(Issue::Unsupported {
                construct,
                range: range(&flag.span),
            });
        }
    }
    Ok(())
}
pub(crate) fn name_valid(name: &str) -> bool {
    let mut b = name.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
struct Walk<'a> {
    names: [Option<&'a str>; 33],
    groups: usize,
    classes: usize,
}
impl<'a> Walk<'a> {
    fn class(&mut self) -> Result<(), Issue> {
        self.classes += 1;
        if self.classes > 512 {
            Err(Issue::TooLarge { bound: 2 })
        } else {
            Ok(())
        }
    }
    fn set(&mut self, set: &ClassSet) -> Result<(), Issue> {
        match set {
            ClassSet::Item(item) => self.item(item),
            ClassSet::BinaryOp(op) => {
                self.set(&op.lhs)?;
                self.set(&op.rhs)
            }
        }
    }
    fn item(&mut self, item: &ClassSetItem) -> Result<(), Issue> {
        match item {
            ClassSetItem::Unicode(_) | ClassSetItem::Perl(_) => self.class(),
            ClassSetItem::Bracketed(b) => {
                self.class()?;
                self.set(&b.kind)
            }
            ClassSetItem::Union(u) => {
                for item in &u.items {
                    self.item(item)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
    fn ast(&mut self, ast: &'a Ast) -> Result<(), Issue> {
        match ast {
            Ast::Dot(_) | Ast::ClassUnicode(_) | Ast::ClassPerl(_) => self.class(),
            Ast::ClassBracketed(b) => {
                self.class()?;
                self.set(&b.kind)
            }
            Ast::Flags(f) => flags(&f.flags),
            Ast::Group(g) => {
                if let GroupKind::CaptureName { name, .. } = &g.kind
                    && !name_valid(&name.name)
                {
                    return Err(Issue::Malformed {
                        part: 4,
                        range: range(&name.span),
                    });
                }
                if g.is_capturing() {
                    self.groups += 1;
                    if self.groups > 32 {
                        return Err(Issue::TooManyGroups {
                            at: g.span.start.offset,
                        });
                    }
                    if let GroupKind::CaptureName { name, .. } = &g.kind {
                        self.names[self.groups] = Some(&name.name);
                    }
                }
                if let Some(f) = g.flags() {
                    flags(f)?;
                }
                self.ast(&g.ast)
            }
            Ast::Repetition(r) => self.ast(&r.ast),
            Ast::Concat(c) => {
                for a in &c.asts {
                    self.ast(a)?;
                }
                Ok(())
            }
            Ast::Alternation(a) => {
                for a in &a.asts {
                    self.ast(a)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
fn dfa(nfa: NFA, reverse: bool) -> Result<DFA, RuntimeError> {
    DFA::builder()
        .configure(
            DFA::config()
                .match_kind(if reverse {
                    MatchKind::All
                } else {
                    MatchKind::LeftmostFirst
                })
                .unicode_word_boundary(true)
                .byte_classes(true)
                .cache_capacity(1 << 20)
                .minimum_cache_clear_count(Some(3))
                .minimum_bytes_per_state(Some(10))
                .specialize_start_states(false),
        )
        .build_from_nfa(nfa)
        .map_err(|_| RuntimeError::InvalidKind)
}
pub(crate) fn compile(
    source: &str,
    work: &mut Work<'_, '_>,
) -> Result<Result<Program, Issue>, RuntimeError> {
    work.poll()?;
    if source.len() > 65_536 {
        return Ok(Err(Issue::TooLong {
            requested: source.len(),
        }));
    }
    work.ticks(source.len())?;
    let initial = work.memory.scratch;
    work.memory.reserve(source.len() * 192)?;
    let ast = match ast::parse::ParserBuilder::new()
        .nest_limit(64)
        .octal(false)
        .build()
        .parse(source)
    {
        Ok(ast) => ast,
        Err(e) => return Ok(Err(syntax_error(e))),
    };
    let mut walk = Walk {
        names: [None; 33],
        groups: 0,
        classes: 0,
    };
    if let Err(issue) = walk.ast(&ast) {
        return Ok(Err(issue));
    }
    work.memory.reserve(walk.classes * 8192)?;
    let hir = match regex_syntax::hir::translate::TranslatorBuilder::new()
        .utf8(true)
        .unicode(true)
        .crlf(true)
        .build()
        .translate(source, &ast)
    {
        Ok(hir) => hir,
        Err(e) => {
            use regex_syntax::hir::ErrorKind::*;
            let part = match e.kind() {
                UnicodePropertyNotFound | UnicodePropertyValueNotFound => 2,
                UnicodePerlClassNotFound => 1,
                _ => 0,
            };
            return Ok(Err(Issue::Malformed {
                part,
                range: range(e.span()),
            }));
        }
    };
    let tree = work.memory.scratch;
    work.memory.reserve(8_388_608)?;
    let forward = match NFA::compiler()
        .configure(NFA::config().nfa_size_limit(Some(1 << 20)).utf8(true))
        .build_from_hir(&hir)
    {
        Ok(nfa) => nfa,
        Err(_) => return Ok(Err(Issue::TooLarge { bound: 0 })),
    };
    if forward.states().len() * (walk.groups + 1) > 262_144 {
        return Ok(Err(Issue::TooLarge { bound: 1 }));
    }
    work.memory.scratch = tree;
    work.memory.reserve(forward.memory_usage())?;
    work.memory.reserve(8_388_608)?;
    let reverse = match NFA::compiler()
        .configure(
            NFA::config()
                .nfa_size_limit(Some(1 << 20))
                .utf8(true)
                .reverse(true)
                .which_captures(WhichCaptures::None),
        )
        .build_from_hir(&hir)
    {
        Ok(nfa) => nfa,
        Err(_) => return Ok(Err(Issue::TooLarge { bound: 0 })),
    };
    let program_bytes = forward.memory_usage() + reverse.memory_usage();
    work.ticks(program_bytes.div_ceil(16))?;
    drop(hir);
    work.memory.scratch = tree;
    work.memory.reserve(program_bytes + size_of::<Program>())?;
    let groups = walk.groups + 1;
    let mut names = work.memory.vector(groups)?;
    let mut name_bytes = 0;
    for name in walk.names[..groups].iter().copied() {
        let name = if let Some(name) = name {
            work.memory.reserve(name.len())?;
            name_bytes += name.len();
            let mut owned = String::new();
            owned.try_reserve_exact(name.len()).map_err(|_| {
                RuntimeError::allocation("String scratch bytes", Some(name.len() as u64))
            })?;
            owned.push_str(name);
            Some(owned)
        } else {
            None
        };
        names.push(name);
    }
    drop(ast);
    let forward = dfa(forward, false)?;
    let reverse = dfa(reverse, true)?;
    let charge = 80
        + program_bytes
        + size_of::<Program>()
        + names.capacity() * size_of::<Option<String>>()
        + name_bytes
        + forward.memory_usage()
        + reverse.memory_usage();
    work.memory.scratch = initial;
    work.memory.reserve(charge)?;
    Ok(Ok(Program {
        forward,
        reverse,
        names,
        charge,
    }))
}
