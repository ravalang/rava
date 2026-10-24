use super::*;
use rava_source::diagnostic::{Explanation, FactValue, Reason};

pub(super) enum Lexical {
    UnterminatedString,
    StringLineBreak,
    Hole,
    UnterminatedEscape,
    UnicodeBraces,
    UnicodeDigits,
    UnicodeScalar,
    UnknownEscape,
    Tab,
    Decimal,
    Integer,
    NativeLiteral,
    UnterminatedPhrase,
    InvalidPhrase,
    Character,
    HeaderContinuation,
}

pub(super) fn lexical(
    source: &SourceSnapshot,
    range: std::ops::Range<usize>,
    problem: Lexical,
) -> Diagnostic {
    use Lexical::*;
    let (reason, message, expected, advice): (_, _, &[&str], _) = match problem {
        UnterminatedString => (
            Reason::SourceString,
            "This String literal needs its closing quote.",
            &["\""],
            "Close the String with a double quote.",
        ),
        Hole => (
            Reason::SourceString,
            "`${` starts a hole, which holds one binding name and closes with `}`.",
            &["${name}", "$$"],
            "Write the name of a binding, as in `\"Hello, ${name}.\"`, or `$$` for a dollar sign. Bind a field or a call with `let` first.",
        ),
        StringLineBreak => (
            Reason::SourceString,
            "This String literal reaches a line break before its closing quote.",
            &["\"", "\\n"],
            "Use `\\n` for a line break inside the String, or close the quote before the end of the line.",
        ),
        UnterminatedEscape => (
            Reason::SourceEscape,
            "The escape after this backslash is unfinished.",
            &["\\\"", "\\\\", "\\n", "\\r", "\\t", "\\u{hex}"],
            "Complete the escape before closing the String.",
        ),
        UnicodeBraces => (
            Reason::SourceEscape,
            "This Unicode escape needs braces around its hexadecimal digits.",
            &["\\u{hex}"],
            "Write `\\u{⟨hexadecimal digits⟩}`.",
        ),
        UnicodeDigits => (
            Reason::SourceEscape,
            "This Unicode escape needs one to six hexadecimal digits.",
            &["1–6 hexadecimal digits followed by }"],
            "Use digits 0–9 and letters a–f inside the braces.",
        ),
        UnicodeScalar => (
            Reason::SourceEscape,
            "This Unicode escape does not identify a Unicode scalar value.",
            &["U+0000–U+D7FF", "U+E000–U+10FFFF"],
            "Surrogate values and values above U+10FFFF cannot appear in a String.",
        ),
        UnknownEscape => (
            Reason::SourceEscape,
            "This escape is not supported in a String.",
            &["\\\"", "\\\\", "\\n", "\\r", "\\t", "\\u{hex}"],
            "Use `\\\\` for a literal backslash, or one of the listed escapes.",
        ),
        Tab => (
            Reason::SourceTab,
            "Use spaces instead of this tab.",
            &["spaces"],
            "Rava uses spaces for source indentation and separation. Tabs are allowed inside literal content.",
        ),
        Decimal => (
            Reason::SourceNumber,
            "This Number literal has an invalid spelling.",
            &[
                "digits.digits",
                "digits.digits followed by e and an integer exponent",
            ],
            "Write digits on both sides of the decimal point. Separators belong between digits.",
        ),
        Integer => (
            Reason::SourceNumber,
            "This Int literal has an invalid spelling.",
            &["decimal digits", "0x followed by hexadecimal digits"],
            "Use decimal digits, or `0x` with hexadecimal digits. Separators belong between digits.",
        ),
        NativeLiteral => (
            Reason::SourceNativeLiteral,
            "This native-format literal needs its closing triple quote.",
            &["\"\"\""],
            "Close the literal with three double quotes.",
        ),
        UnterminatedPhrase => (
            Reason::SourcePhrase,
            "This escaped function phrase needs its closing backtick.",
            &["`"],
            "Close the phrase on the same line.",
        ),
        InvalidPhrase => (
            Reason::SourcePhrase,
            "This escaped function phrase needs lowercase words separated by spaces.",
            &["lowercase identifiers separated by spaces"],
            "Remove leading or trailing spaces and use the same words as the function declaration.",
        ),
        HeaderContinuation => (
            Reason::SourceIndentation,
            "The header above needs its `=` before this line, or this line needs to be indented deeper to continue it.",
            &["=", "deeper indentation"],
            "A definition's header continues until the `=` that begins its body, and each continuation line is indented deeper than `def`.",
        ),
        Character => (
            Reason::SourceCharacter,
            "This character cannot appear in Rava source here.",
            &["a Rava token"],
            "Check for a pasted character or punctuation from another language.",
        ),
    };
    let at = source
        .span(range.clone())
        .expect("lexer positions are original UTF-8 boundaries");
    let mut e = Explanation::new(reason);
    e.fact(
        FactValue::Syntax {
            expected: expected.iter().map(|s| (*s).into()).collect(),
            found: source.text()[range].into(),
        },
        Some(at),
    );
    let insertion = matches!(
        problem,
        UnterminatedString | UnterminatedPhrase | NativeLiteral
    );
    let focus = if insertion { at.end_anchor() } else { at };
    if insertion {
        e.fact(
            FactValue::Insertion {
                expected: Some(expected[0].into()),
            },
            Some(focus),
        );
    }
    let mut d = Diagnostic::at("E_PARSE", "R007", message, focus).explained(e);
    d.notes.push(advice.into());
    d
}

pub(super) fn limit(
    span: Span,
    resource: &str,
    maximum: usize,
    observed: usize,
    rule: &'static str,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::SourceLimit);
    e.fact(
        FactValue::Operation("reading source syntax".into()),
        Some(span),
    );
    e.fact(
        FactValue::Budget {
            name: resource.into(),
            maximum: Some(maximum as u64),
            observed: Some(observed as u64),
        },
        Some(span),
    );
    Diagnostic::at(
        "E_LIMIT",
        rule,
        format!("This source uses {observed} {resource}; the supported limit is {maximum}."),
        span,
    )
    .explained(e)
}

fn token_name(kind: &Kind) -> String {
    match kind {
        Kind::Word(word) | Kind::Phrase(word) => format!("`{word}`"),
        Kind::Symbol(symbol) => format!("`{symbol}`"),
        Kind::Compare(op) => format!("`{op}`"),
        Kind::Integer(_) => "an Int literal".into(),
        Kind::Number(_) => "a Number literal".into(),
        Kind::String(_) | Kind::Template(_) => "a String literal".into(),
        Kind::Deferred(literal) => format!("a {} literal", literal.kind),
        Kind::Newline => "a line break".into(),
        Kind::Indent => "an indented block".into(),
        Kind::Dedent => "the end of this block".into(),
        Kind::Eof => "the end of the source".into(),
        Kind::Space => "space".into(),
        Kind::Comment => "a comment".into(),
        Kind::Possessive => "`'s`".into(),
    }
}

impl Parser {
    pub(super) fn expected(&self, kind: Kind) -> Diagnostic {
        let expected = token_name(&kind);
        let current = self.current();
        let found = token_name(&current.kind);
        let mut e = Explanation::new(Reason::ExpectedSyntax);
        e.fact(
            FactValue::Syntax {
                expected: vec![expected.clone()],
                found: found.clone(),
            },
            Some(current.span),
        );
        let mut d = Diagnostic::at(
            "E_PARSE",
            "R007",
            format!("This part needs {expected} before {found}."),
            current.span.start_anchor(),
        );
        match &kind {
            Kind::Word(word) => {
                e.fact(
                    FactValue::Insertion {
                        expected: Some(word.clone()),
                    },
                    Some(current.span.start_anchor()),
                );
            }
            Kind::Symbol(symbol) => {
                e.fact(
                    FactValue::Insertion {
                        expected: Some(symbol.to_string()),
                    },
                    Some(current.span.start_anchor()),
                );
            }
            Kind::Indent => d
                .notes
                .push("Indent the following statement under this declaration or branch.".into()),
            Kind::Newline => d
                .notes
                .push("Continue the next statement on a new line.".into()),
            _ => {}
        }
        d.explained(e)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Grammar {
    DeclaredPhrase,
    CountThreshold,
    TextAdjacent,
    TextLiteral,
    QuantifierOperand,
    PercentAdjacent,
    PercentDigits,
    Aggregate,
    QueryStage,
    RecordField,
    ClosedMember,
    PublicMember,
    ComparisonCapability,
    ComparisonKey,
    ComparisonFinal,
    PublicDeclaration,
    HeaderOrder,
    DomainOrder,
    DuplicateDomain,
    FunctionPhrase,
    Statement,
    MatchArm,
    ConditionOtherwise,
    TopLevelWildcard,
    ComparisonGrouping,
    ComparisonSubject,
    NegatedGreater,
    NegatedLess,
    NegatedAtLeast,
    NegatedAtMost,
    MoreThanValue,
    FewerThanValue,
    Label,
    FunctionTypeLabel,
    PathAdjacency,
    FunctionName,
    LiteralPath,
    RepeatedPropagation,
    BecauseCase,
    InlineArmBlock,
    ImperfectWith,
    ConstructorWith,
    OrdinaryName,
    CapitalName,
    ConstructorOperand,
    SubjectProjection,
    NegativePattern,
    Pattern,
    Expression,
    SeparateLocalName,
    ConditionalOperand,
    NotOperand,
    Declaration,
    StatementProfile,
    ExpressionProfile,
    PatternProfile,
    FieldPattern,
    TypeEnd,
}
impl Parser {
    pub(super) fn grammar(&self, problem: Grammar) -> Diagnostic {
        let (code, rule) = match problem {
            Grammar::Declaration | Grammar::StatementProfile => ("E_UNSUPPORTED_FEATURE", "R002"),
            Grammar::FieldPattern => ("E_UNSUPPORTED_FEATURE", "R023"),
            _ => ("E_PARSE", "R007"),
        };
        let at = if matches!(
            problem,
            Grammar::ComparisonCapability | Grammar::ComparisonKey
        ) && matches!(
            self.current().kind,
            Kind::Newline | Kind::Dedent | Kind::Eof
        ) {
            self.current().span.start_anchor()
        } else {
            self.current().span
        };
        self.grammar_at(problem, at, code, rule)
    }
    pub(super) fn grammar_at(
        &self,
        problem: Grammar,
        at: Span,
        code: &'static str,
        rule: &'static str,
    ) -> Diagnostic {
        let (message, expected, advice): (_, &[&str], _) = match problem {
            Grammar::DeclaredPhrase => (
                "This position needs a declared phrase.",
                &["a noun, member or rule phrase"],
                "Use the words from the corresponding narrative declaration.",
            ),
            Grammar::CountThreshold => (
                "This count needs an Int expression.",
                &["an Int literal", "a binding", "a parenthesized expression"],
                "Write the count directly, name an Int binding, or put a calculation in parentheses.",
            ),
            Grammar::TextAdjacent => (
                "The Text prefix must touch its opening quote.",
                &["text\"content\""],
                "Remove the space between `text` and the double quote.",
            ),
            Grammar::TextLiteral => (
                "This position needs a Text literal.",
                &["text\"content\""],
                "Write the text inside double quotes immediately after `text`.",
            ),
            Grammar::QuantifierOperand => (
                "Group this quantified expression before using it as an operand.",
                &["(⟨quantified expression⟩)"],
                "Put parentheses around the complete quantified expression.",
            ),
            Grammar::PercentAdjacent => (
                "The percentage sign must touch its number.",
                &["digits%"],
                "Remove the space before `%`.",
            ),
            Grammar::PercentDigits => (
                "This percentage needs decimal digits.",
                &["digits%", "digits.digits%"],
                "Percentage literals use decimal notation without digit separators or an exponent.",
            ),
            Grammar::Aggregate => (
                "Choose an aggregate operation here.",
                &["count", "sum", "average", "minimum", "maximum"],
                "Use `count` for the number of items; the other aggregates need a value for each item.",
            ),
            Grammar::QueryStage => (
                "This query needs a stage.",
                &[
                    "keep those where",
                    "then transform each to",
                    "then group by",
                    "then sort by",
                    "then unique by",
                    "then take first",
                    "then join with",
                    "then calculate",
                ],
                "Add a query stage after the source and its item binding.",
            ),
            Grammar::RecordField => (
                "This record needs at least one field.",
                &["⟨field⟩ of ⟨Type⟩"],
                "Add an indented field declaration after `has`.",
            ),
            Grammar::ClosedMember => (
                "A closed type keeps its representation inside its declaring module.",
                &["a field name followed by `of`"],
                "Declare the field directly; the closed type supplies its access policy.",
            ),
            Grammar::PublicMember => (
                "Ordinary record fields are public by default.",
                &["a field name followed by `of`", "private ⟨field⟩ of ⟨Type⟩"],
                "Declare the field directly, or mark an owner-only field `private`.",
            ),
            Grammar::ComparisonCapability => (
                "Choose the comparison this type supports.",
                &["equality", "order"],
                "Use `supports equality using function ⟨key⟩` or `supports order using function ⟨key⟩`.",
            ),
            Grammar::ComparisonKey => (
                "Name the function that supplies this type’s comparison key.",
                &["an unqualified function phrase"],
                "Write the key function’s declared name after `using function`.",
            ),
            Grammar::ComparisonFinal => (
                "Comparison clauses follow the type’s complete representation.",
                &[
                    "another comparison clause",
                    "the end of the type declaration",
                ],
                "Place every field or case before the comparison clauses.",
            ),
            Grammar::PublicDeclaration => (
                "`public` needs a declaration that can be exported.",
                &["def", "type", "alias", "rule", "noun", "members"],
                "Place `public` before the declaration to export.",
            ),
            Grammar::HeaderOrder => (
                "This module header appears after a declaration.",
                &["domain and imports before declarations"],
                "Move the domain and import declarations to the start of the module.",
            ),
            Grammar::DomainOrder => (
                "The domain must appear before this module’s imports.",
                &["domain before imports"],
                "Move the domain declaration above the first import.",
            ),
            Grammar::DuplicateDomain => (
                "This module already has a domain.",
                &["one domain declaration per module"],
                "Keep the domain that identifies this module and remove the duplicate declaration.",
            ),
            Grammar::FunctionPhrase => (
                "Function phrases use lowercase words.",
                &["lowercase words", "an escaped function phrase"],
                "Use lowercase identifiers separated by spaces, or put the whole phrase in backticks.",
            ),
            Grammar::Statement => (
                "This block needs a statement.",
                &["let", "return", "when", "repeat", "for each", "call"],
                "Indent the statement under the declaration or branch that owns the block.",
            ),
            Grammar::MatchArm => (
                "This `when` needs a pattern arm before `otherwise`.",
                &["is ⟨pattern⟩ then"],
                "Add an `is` arm for a case of the subject, followed by its indented body.",
            ),
            Grammar::ConditionOtherwise => (
                "This list of conditions needs an `otherwise` arm at the end.",
                &["otherwise"],
                "Rava cannot prove that the conditions cover every case, so the last arm says what happens when none of them is true.",
            ),
            Grammar::ComparisonSubject => (
                "Write the subject of this comparison.",
                &["it is ⟨value⟩", "⟨subject⟩ is ⟨value⟩"],
                "A rule can reuse `it` after `and` while its direct-subject comparison chain continues. Write the subject here to start a new comparison.",
            ),
            Grammar::NegatedGreater => (
                "Write `is at most` here instead of `is not greater than`.",
                &["is at most ⟨value⟩"],
                "Each comparison has one phrase, and the opposite of `is greater than` is `is at most`.",
            ),
            Grammar::NegatedLess => (
                "Write `is at least` here instead of `is not less than`.",
                &["is at least ⟨value⟩"],
                "Each comparison has one phrase, and the opposite of `is less than` is `is at least`.",
            ),
            Grammar::NegatedAtLeast => (
                "Write `is less than` here instead of `is not at least`.",
                &["is less than ⟨value⟩"],
                "Each comparison has one phrase, and the opposite of `is at least` is `is less than`.",
            ),
            Grammar::NegatedAtMost => (
                "Write `is greater than` here instead of `is not at most`.",
                &["is greater than ⟨value⟩"],
                "Each comparison has one phrase, and the opposite of `is at most` is `is greater than`.",
            ),
            Grammar::MoreThanValue => (
                "Write `is greater than` to compare two values.",
                &["is greater than ⟨value⟩"],
                "`more than` counts members in a quantity such as `more than 3 of servers as server satisfy …`, while two values are compared with `is greater than`.",
            ),
            Grammar::FewerThanValue => (
                "Write `is less than` to compare two values.",
                &["is less than ⟨value⟩"],
                "`fewer than` counts members in a quantity such as `fewer than 3 of servers as server satisfy …`, while two values are compared with `is less than`.",
            ),
            Grammar::ComparisonGrouping => (
                "These comparisons need an explicit grouping.",
                &["(⟨comparison⟩) and (⟨comparison⟩)"],
                "Write each comparison separately and join the Bool results with `and` or `or`.",
            ),
            Grammar::Label => (
                "This argument needs a lowercase label.",
                &["⟨label⟩: ⟨expression⟩"],
                "Use the external label from the function declaration, followed by a colon and the argument.",
            ),
            Grammar::FunctionTypeLabel => (
                "This function type needs a lowercase parameter label.",
                &["⟨label⟩ of ⟨Type⟩"],
                "Use the same external label as the function value that this type describes.",
            ),
            Grammar::PathAdjacency => (
                "The dots in this path must touch the names on both sides.",
                &["Name.Member"],
                "Remove spaces around the dots in this path.",
            ),
            Grammar::FunctionName => (
                "This function reference needs a function phrase.",
                &["function ⟨phrase⟩"],
                "Use the declared function’s words, including a module prefix when needed.",
            ),
            Grammar::LiteralPath => (
                "This extraction needs a field path in a String literal.",
                &["extract path \"⟨field⟩.⟨field⟩\" from ⟨value⟩"],
                "Write the literal path in double quotes after `extract path`, followed by `from` and the source value.",
            ),
            Grammar::RepeatedPropagation => (
                "Give the first propagated value a name before propagating again.",
                &["let ⟨name⟩ be ⟨outcome⟩?"],
                "Use an intermediate binding so each `?` has its own Outcome and failure path.",
            ),
            Grammar::OrdinaryName => (
                "This binding needs an ordinary lowercase name.",
                &["a lowercase identifier other than a reserved word"],
                "Choose a name beginning with a lowercase letter or underscore.",
            ),
            Grammar::CapitalName => (
                "This type or case needs a capitalized name.",
                &["a capitalized identifier"],
                "Begin the name with an uppercase letter.",
            ),
            Grammar::ConstructorOperand => (
                "Group this constructor and its payload before using it as an operand.",
                &["(⟨Case⟩ with ⟨payload⟩)"],
                "Put parentheses around the constructor and its complete payload expression.",
            ),
            Grammar::SubjectProjection => (
                "Use `its` to read a field of the current subject.",
                &["its ⟨field⟩"],
                "Replace `it’s` or `it's` with `its` before the field name.",
            ),
            Grammar::NegativePattern => (
                "This negative pattern needs an Int literal after `-`.",
                &["an Int literal"],
                "Use `is -⟨digits⟩ then` for a negative integer case.",
            ),
            Grammar::TopLevelWildcard => (
                "Write `is anything` here, or drop the subject and list the conditions.",
                &[
                    "is anything where ⟨condition⟩ then",
                    "when (no subject) ⟨condition⟩ then",
                ],
                "`_` stands for a value inside a pattern, such as `is Paid with _`, while a whole arm that matches any subject is `is anything`, and a list of conditions is written as `when` on its own line followed by each condition and `then`.",
            ),
            Grammar::ImperfectWith => (
                "`imperfect` needs `with` before its reason.",
                &["imperfect with ⟨reason⟩"],
                "A failure is written `imperfect with` and then the reason, as in `imperfect with SummaryAppIssue.Location with issue`.",
            ),
            Grammar::ConstructorWith => (
                "A case and its value are joined by `with`.",
                &["⟨Case⟩ with ⟨value⟩"],
                "Write `with` between the case and the value it carries, as in `perfect with value` or `Issue.Reading with issue`.",
            ),
            Grammar::InlineArmBlock => (
                "Move this value to its own lines under `then`; only a value that fits on one line can share the arm's line.",
                &["is ⟨pattern⟩ then", "  yield ⟨value with its block⟩"],
                "An arm may keep one `yield` or `return` on its own line, as in `is perfect with value then yield value`. A value with an indented block of its own, such as `when` with arms, starts on the next line, indented under `then`.",
            ),
            Grammar::BecauseCase => (
                "Name the case of this function's reason after `because`.",
                &["? because ⟨Case⟩"],
                "`? because Input` passes the failure on as the `Input` case of the reason in this function's result, so the word after `because` is one of that type's cases.",
            ),
            Grammar::Pattern => (
                "This arm needs a pattern.",
                &[
                    "a literal",
                    "anything",
                    "a constructor pattern",
                    "has fields (...)",
                ],
                "Choose a pattern supported by the subject’s type.",
            ),
            Grammar::Expression => (
                "This position needs an expression.",
                &[
                    "a literal",
                    "a binding",
                    "a call",
                    "a parenthesized expression",
                ],
                "Supply a value in this position.",
            ),
            Grammar::SeparateLocalName => (
                "This argument label needs a separate local name.",
                &["⟨label⟩ ⟨name⟩ of ⟨Type⟩"],
                "For example, `by factor of Int` exposes `by:` to callers and names the value `factor` in the body.",
            ),
            Grammar::ConditionalOperand => (
                "Group this conditional before using it as an operand.",
                &["(when ⟨condition⟩ then ⟨value⟩ otherwise ⟨value⟩)"],
                "Put parentheses around the complete conditional.",
            ),
            Grammar::NotOperand => (
                "Group this negation before using it as an operand.",
                &["(not ⟨condition⟩)"],
                "Put parentheses around `not` and its condition.",
            ),
            Grammar::Declaration => (
                "This position needs a top-level declaration.",
                &["def", "type", "alias", "rule", "noun", "members"],
                "Use `def` to declare a function, or place a statement inside an existing function.",
            ),
            Grammar::StatementProfile => (
                "This is not a supported statement form.",
                &["let", "return", "when", "repeat", "for each", "call"],
                "Use a statement from the current Rava source grammar.",
            ),
            Grammar::ExpressionProfile => (
                "This expression form needs its complete syntax.",
                &["a complete Rava expression"],
                "Check the words and delimiters required by this construct.",
            ),
            Grammar::PatternProfile => (
                "This pattern form is unavailable for this source profile.",
                &["a supported literal or constructor pattern"],
                "Use a pattern supported by the declared subject type.",
            ),
            Grammar::TypeEnd => (
                "The type ends before this text.",
                &["the end of the type"],
                "Write exactly one type, such as `List of Int`.",
            ),
            Grammar::FieldPattern => (
                "This pattern needs `fields` or a list decomposition.",
                &[
                    "has fields (⟨field⟩ as ⟨name⟩)",
                    "has first as ⟨head⟩ and rest as ⟨tail⟩",
                ],
                "Choose a record field pattern or the complete list decomposition syntax.",
            ),
        };
        let found = self
            .tokens
            .iter()
            .find(|t| t.span == at)
            .map(|t| token_name(&t.kind))
            .unwrap_or_else(|| "this source form".into());
        let mut e = Explanation::new(Reason::ExpectedSyntax);
        e.fact(
            FactValue::Syntax {
                expected: expected.iter().map(|s| (*s).into()).collect(),
                found,
            },
            Some(at),
        );
        if at.range().is_empty()
            && matches!(
                problem,
                Grammar::ComparisonCapability | Grammar::ComparisonKey
            )
        {
            let expected = match problem {
                Grammar::ComparisonCapability => "equality or order",
                Grammar::ComparisonKey => "key function",
                _ => unreachable!(),
            };
            e.fact(
                FactValue::Insertion {
                    expected: Some(expected.into()),
                },
                Some(at),
            );
        }
        let mut d = Diagnostic::at(code, rule, message, at).explained(e);
        d.notes.push(advice.into());
        d
    }
}

pub(super) fn delimiter(
    source: &SourceSnapshot,
    at: Span,
    open: Option<(u8, usize)>,
    found: Option<u8>,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::SourceDelimiter);
    let expected = open.map(|(byte, _)| match byte {
        b'(' => ')',
        b'[' => ']',
        _ => '}',
    });
    e.fact(
        FactValue::Syntax {
            expected: expected.map(|v| vec![v.to_string()]).unwrap_or_default(),
            found: found
                .map(|v| char::from(v).to_string())
                .unwrap_or_else(|| "end of source".into()),
        },
        Some(at),
    );
    let message = match (expected, found) {
        (Some(expected), Some(found)) => format!(
            "This expression closes with `{expected}`, but found `{}`.",
            char::from(found)
        ),
        (Some(expected), None) => {
            e.fact(
                FactValue::Insertion {
                    expected: Some(expected.to_string()),
                },
                Some(at),
            );
            format!("This expression still needs `{expected}`.")
        }
        (None, Some(found)) => format!(
            "There is no open expression for this `{}` to close.",
            char::from(found)
        ),
        (None, None) => unreachable!("a delimiter error has an opener or closer"),
    };
    let mut d = Diagnostic::at("E_PARSE", "R007", message, at);
    if let Some((byte, offset)) = open {
        let origin = span(source, offset, offset + 1);
        e.fact(
            FactValue::Syntax {
                expected: vec![expected.unwrap().to_string()],
                found: char::from(byte).to_string(),
            },
            Some(origin),
        );
        d.labels.push(rava_source::Label {
            span: origin,
            message: "This is the opening delimiter.".into(),
            primary: false,
        });
    }
    d.notes.push(match (expected, found) {
        (Some(expected), Some(_)) => format!("Replace this closing delimiter with `{expected}`."),
        (Some(expected), None) => format!("Add `{expected}` after the last value in this expression."),
        (None, Some(_)) => "Remove this closing delimiter, or add the matching opener where the expression should begin.".into(),
        _ => unreachable!(),
    });
    d.explained(e)
}

pub(super) fn indentation(at: Span, width: usize, enclosing: &[(usize, Span)]) -> Diagnostic {
    let mut e = Explanation::new(Reason::SourceIndentation);
    let columns: Vec<_> = enclosing
        .iter()
        .map(|(width, _)| format!("{width} spaces"))
        .collect();
    e.fact(
        FactValue::Syntax {
            expected: columns.clone(),
            found: format!("{width} spaces"),
        },
        Some(at),
    );
    let mut d = Diagnostic::at(
        "E_PARSE",
        "R007",
        format!("This line starts with {width} spaces and does not align with an enclosing block."),
        at,
    );
    for (width, origin) in enclosing.iter().rev().take(3) {
        e.fact(
            FactValue::Syntax {
                expected: vec![format!("{width} spaces")],
                found: format!("{width} spaces"),
            },
            Some(*origin),
        );
        if *width > 0 {
            d.labels.push(rava_source::Label {
                span: *origin,
                message: format!("This block starts with {width} spaces."),
                primary: false,
            });
        }
    }
    d.notes.push(format!(
        "Align this line at {} according to the block it belongs to.",
        columns.join(", ")
    ));
    d.explained(e)
}
