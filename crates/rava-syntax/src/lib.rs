//! Lossless tokens and bounded recursive-descent/Pratt parsing for native Rava.
#![forbid(unsafe_code)]

use rava_source::{Diagnostic, SourceSnapshot, Span};
mod concepts;
pub use concepts::*;
mod diagnostics;
mod functional;
mod narrative;
pub use narrative::*;
mod records;
mod variants;
pub use functional::*;
pub use records::*;
pub use variants::*;

pub const MAX_STRING_BYTES: usize = 1_048_576;
pub const MAX_TOKENS: usize = 262_144;
pub const MAX_DEPTH: usize = 128;
pub const MAX_LITERAL_DIGITS: usize = 4096;
pub const MAX_DIAGNOSTICS: usize = 100;
pub const MAX_MATCH_ARMS: usize = 128;
/// The constructor name `? otherwise` gives its first arm; the checker reads it as `perfect`
/// for an Outcome subject and `present` for an Option subject.
pub const REPLACED_SUCCESS: &str = "?success";
/// The call a string hole becomes; the checker writes its value as text by type.
pub const HOLE_TEXT: &str = "?hole text";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeferredLiteral {
    pub origin: rava_source::SourceFragment,
    pub bindings: Vec<(String, String, Span)>,
    pub milestone: u8,
    pub kind: String,
    pub value: String,
}
/// A piece of a string literal with holes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplatePart {
    Text(String),
    Hole(String, Span),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Deferred(Box<DeferredLiteral>),
    Word(String),
    Phrase(String),
    Integer(String),
    Number(String),
    String(String),
    /// A string literal with holes: its text pieces and the binding names
    /// between them.
    Template(Vec<TemplatePart>),
    Symbol(char),
    Possessive,
    Compare(&'static str),
    Space,
    Comment,
    Newline,
    Indent,
    Dedent,
    Eof,
}
#[derive(Clone, Debug)]
pub struct Token {
    pub kind: Kind,
    pub span: Span,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    Applied(Box<TypeApplication>),
    Function(Box<FunctionType>),
    Named(Box<NamedType>),
    String,
    Int,
    Number,
    Bool,
    Unit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binary {
    Add,
    Subtract,
    Multiply,
    Divide,
    Equal,
    Unequal,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unary {
    Plus,
    Negate,
    Not,
}
#[derive(Clone, Debug)]
pub struct Argument {
    pub label: String,
    pub span: Span,
    pub value: Expr,
}
#[derive(Clone, Debug)]
pub enum ExprKind {
    Missing(Box<MissingExpr>),
    Deferred(Box<DeferredLiteral>),
    Narrative(Box<NarrativeExpr>),
    Lambda(Box<Function>),
    FunctionRef {
        name: String,
        name_span: Span,
    },
    List(Vec<Expr>),
    Pair(Box<Expr>, Box<Expr>),
    Propagate(Box<Expr>),
    Extract(Box<ExtractExpr>),
    CoreBlock {
        statements: Vec<Statement>,
        result: Box<Expr>,
    },
    CoreList(Box<CoreListExpr>),
    Intrinsic(Box<IntrinsicExpr>),
    Constructor(Box<ConstructorExpr>),
    Record(Box<RecordExpr>),
    Projection(Box<ProjectionExpr>),
    Repeat(Box<RepeatExpr>),
    Match {
        subject: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    String(String),
    Pipeline {
        initial: Box<Expr>,
        stages: Vec<Expr>,
        result: Box<Expr>,
    },
    Integer(String),
    Number(String),
    Bool(bool),
    Unit,
    Name(String),
    Unary(Unary, Box<Expr>),
    Binary(Binary, Box<Expr>, Box<Expr>),
    Call {
        name: String,
        name_span: Box<Span>,
        arguments: Vec<Argument>,
    },
    Conditional {
        condition: Box<Expr>,
        yes: Box<Expr>,
        no: Box<Expr>,
    },
}
/// An expression gap retained for analysis. It is never executable syntax.
#[derive(Clone, Debug)]
pub struct MissingExpr {
    pub hole: usize,
    pub role: String,
    pub anchor: Span,
    pub related_tokens: Vec<Token>,
}
#[derive(Clone, Debug)]
pub struct RepeatExpr {
    pub state: String,
    pub state_span: Span,
    pub initial: Box<Expr>,
    pub statements: Vec<Statement>,
}
#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
    depth: usize,
    /// A binary operator as the source spells it (`==`, `is equal to`, `plus`), so that
    /// diagnostics can name it as written. Generated expressions have none.
    operator: Option<Box<str>>,
}
impl Expr {
    pub fn new(kind: ExprKind, span: Span) -> Self {
        Self {
            kind,
            span,
            depth: 1,
            operator: None,
        }
    }
    pub fn unit(span: Span) -> Self {
        Self {
            kind: ExprKind::Unit,
            span,
            depth: 1,
            operator: None,
        }
    }
    /// The binary operator as written in the source, when the parser saw it.
    pub fn written_operator(&self) -> Option<&str> {
        self.operator.as_deref()
    }
}
#[derive(Clone, Debug)]
pub enum Statement {
    ForEach(Box<ForEach>),
    CoreExit {
        kind: LoopExit,
        value: Expr,
        depth: usize,
        span: Span,
    },
    CoreTrap(Span),
    Let {
        name: String,
        span: Span,
        annotation: Option<Type>,
        value: Expr,
    },
    Return(Expr),
    Yield(Expr),
    Perform(Expr),
    Match(Expr),
    LoopExit {
        kind: LoopExit,
        value: Option<Expr>,
        span: Span,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopExit {
    Skip,
    Stop,
    Next,
    Finish,
}
#[derive(Clone, Debug)]
pub enum PatternKind {
    Empty,
    Cons {
        head: (String, Span),
        tail: (String, Span),
    },
    /// `(left, right)`, each side a pattern (Design 117).
    Pair {
        left: Box<Pattern>,
        right: Box<Pattern>,
    },
    Constructor(ConstructorPattern),
    Fields(Vec<FieldPattern>),
    /// `anything` or `otherwise` for a whole subject, `_` inside a pattern.
    Anything,
    Literal(Expr),
    /// A name bound to the value at a payload or pair position.
    Name(String),
}
#[derive(Clone, Debug)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}
impl Pattern {
    /// The pattern that binds `name` to the value at its position.
    pub fn name(name: String, span: Span) -> Self {
        Self {
            kind: PatternKind::Name(name),
            span,
        }
    }
    /// The name this pattern binds when it is only a name.
    pub fn bound_name(&self) -> Option<(&str, Span)> {
        match &self.kind {
            PatternKind::Name(name) => Some((name, self.span)),
            _ => None,
        }
    }
    /// Whether some value of the position's type does not match: a name and
    /// `_` always match, a pair when both sides do.
    pub fn refutable(&self) -> bool {
        match &self.kind {
            PatternKind::Name(_) | PatternKind::Anything => false,
            PatternKind::Pair { left, right } => left.refutable() || right.refutable(),
            _ => true,
        }
    }
}
#[derive(Clone, Debug)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub statements: Vec<Statement>,
    pub span: Span,
}
impl Statement {
    pub fn span(&self) -> Span {
        match self {
            Self::ForEach(value) => value.span,
            Self::CoreExit { span, .. } | Self::CoreTrap(span) => *span,
            Self::Let { span, .. } | Self::LoopExit { span, .. } => *span,
            Self::Return(e) | Self::Yield(e) | Self::Perform(e) | Self::Match(e) => e.span,
        }
    }
    fn depth(&self) -> usize {
        match self {
            Self::ForEach(value) => {
                value
                    .statements
                    .iter()
                    .map(Statement::depth)
                    .chain([value.input.depth])
                    .max()
                    .unwrap_or(0)
                    + 1
            }
            Self::CoreExit { value, .. } => value.depth,
            Self::CoreTrap(_) => 1,
            Self::Let { value, .. }
            | Self::Return(value)
            | Self::Yield(value)
            | Self::Perform(value)
            | Self::Match(value) => value.depth,
            Self::LoopExit { value, .. } => value.as_ref().map_or(0, |e| e.depth),
        }
    }
}
#[derive(Clone, Debug)]
pub struct Parameter {
    pub label: String,
    pub name: String,
    pub ty: Type,
    pub ty_span: Span,
    pub span: Span,
    pub name_span: Span,
    pub default: Option<Expr>,
}
#[derive(Clone, Debug)]
pub struct Function {
    pub name_span: Span,
    pub generics: Vec<TypeParameter>,
    pub constraints: Vec<TypeConstraint>,
    pub name: String,
    pub span: Span,
    pub parameters: Vec<Parameter>,
    pub result: Type,
    pub result_span: Span,
    pub effects: Vec<String>,
    pub effect_spans: Vec<Span>,
    pub effects_span: Option<Span>,
    pub statements: Vec<Statement>,
}
#[derive(Clone, Debug, Default)]
pub struct Module {
    pub imports: Vec<Import>,
    pub public: std::collections::BTreeSet<String>,
    pub constants: Vec<Statement>,
    pub rules: Vec<RuleDeclaration>,
    pub nouns: Vec<NounDeclaration>,
    pub members: Vec<MembersDeclaration>,
    pub aliases: Vec<AliasDeclaration>,
    pub domain: Option<String>,
    pub domain_span: Option<Span>,
    pub variants: Vec<VariantDeclaration>,
    pub records: Vec<RecordDeclaration>,
    pub comparisons: Vec<TypeComparison>,
    pub functions: Vec<Function>,
    pub tokens: Vec<Token>,
}
#[derive(Clone, Debug)]
pub struct Import {
    pub domain: String,
    pub domain_span: Span,
    pub alias: String,
    pub alias_span: Span,
    pub span: Span,
}
#[derive(Clone, Debug)]
pub struct Parsed {
    pub module: Module,
    pub diagnostics: Vec<Diagnostic>,
    complete: Option<CompleteModule>,
}

/// The parser alone can certify a complete module. The frozen module remains
/// independent of the public recovered tree used for editor analysis.
#[derive(Clone, Debug)]
pub struct CompleteModule(Module);
impl CompleteModule {
    pub fn module(&self) -> &Module {
        &self.0
    }
    pub fn into_module(self) -> Module {
        self.0
    }
    pub fn belongs_to(&self, source: &SourceSnapshot) -> bool {
        self.0.tokens.first().is_some_and(|t| {
            t.span.file() == source.file() && t.span.revision() == source.revision()
        })
    }
}
impl Parsed {
    pub fn complete(&self) -> Option<&CompleteModule> {
        self.complete.as_ref()
    }
}
pub fn parse_complete(source: &SourceSnapshot) -> Result<CompleteModule, Vec<Diagnostic>> {
    let parsed = parse_recovering(source);
    parsed.complete.ok_or(parsed.diagnostics)
}

fn span(source: &SourceSnapshot, start: usize, end: usize) -> Span {
    source
        .span(start..end)
        .expect("scanner positions are UTF-8 boundaries")
}
fn joined(a: Span, b: Span) -> Span {
    a.join(b).expect("tokens share one source revision")
}
fn error(
    source: &SourceSnapshot,
    start: usize,
    end: usize,
    problem: diagnostics::Lexical,
) -> Diagnostic {
    diagnostics::lexical(source, start..end, problem)
}
fn valid_digits(s: &str, radix: u32) -> bool {
    s.split('_')
        .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii() && c.is_digit(radix)))
}
fn valid_decimal(raw: &str) -> bool {
    let Some((whole, tail)) = raw.split_once('.') else {
        return false;
    };
    if !valid_digits(whole, 10) {
        return false;
    }
    let mut pieces = tail.split(['e', 'E']);
    if !valid_digits(pieces.next().unwrap_or(""), 10) {
        return false;
    }
    if let Some(exp) = pieces.next() {
        let exp = exp.strip_prefix(['+', '-']).unwrap_or(exp);
        if exp.is_empty() || !exp.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    pieces.next().is_none()
}

/// A hole's place in a string literal's text, its binding name and its span.
type StringHole = (usize, String, Span);

/// A string literal's text and end, with each hole's place in the text, its binding name and
/// its span. `$$` writes one `$`.
fn string_literal(
    source: &SourceSnapshot,
    start: usize,
    interpolate: bool,
) -> Result<(String, usize, Vec<StringHole>), Diagnostic> {
    let mut holes = Vec::new();
    let mut value = String::new();
    let end = decode_string(
        source,
        start,
        start + 1,
        None,
        &mut value,
        &mut holes,
        interpolate,
    )?;
    Ok((value, end, holes))
}
/// A multi-line literal: `"""` ends its line, the content starts on the next one, and the
/// closing `"""` stands alone on its own line. Its column is removed from every content line,
/// lines are joined with LF, and the line break before the closing delimiter is not part of
/// the value. Escapes and holes are those of single-line literals.
fn multiline_literal(
    source: &SourceSnapshot,
    start: usize,
    interpolate: bool,
) -> Result<(String, usize, Vec<StringHole>), Diagnostic> {
    let text = source.text();
    let after_open = start + 3;
    let Some(open_end) = text[after_open..].find('\n').map(|at| after_open + at) else {
        return Err(error(
            source,
            start,
            text.len(),
            diagnostics::Lexical::UnterminatedMultiline,
        ));
    };
    let rest = text[after_open..open_end].trim_end_matches('\r').trim();
    if !rest.is_empty() && !rest.starts_with('#') {
        return Err(error(
            source,
            after_open,
            open_end,
            diagnostics::Lexical::MultilineOpening,
        ));
    }
    // The content lines, as source ranges, up to the line that closes the literal.
    let mut lines = Vec::new();
    let mut line_start = open_end + 1;
    let (close_start, close_end) = loop {
        if line_start > text.len() {
            return Err(error(
                source,
                start,
                text.len(),
                diagnostics::Lexical::UnterminatedMultiline,
            ));
        }
        let line_end = text[line_start..]
            .find('\n')
            .map_or(text.len(), |at| line_start + at);
        let line = text[line_start..line_end].trim_end_matches('\r');
        let trimmed = line.trim_start_matches([' ', '\t']);
        if trimmed == "\"\"\"" {
            break (line_start, line_start + line.len());
        }
        // An unescaped `"""` anywhere else in a line: the closing delimiter stands alone.
        let mut escaped = false;
        for (at, byte) in line.bytes().enumerate() {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if line.as_bytes()[at..].starts_with(b"\"\"\"") {
                return Err(error(
                    source,
                    line_start + at,
                    line_start + at + 3,
                    diagnostics::Lexical::MultilineClosing,
                ));
            }
        }
        lines.push((line_start, line_start + line.len()));
        if line_end == text.len() {
            return Err(error(
                source,
                start,
                text.len(),
                diagnostics::Lexical::UnterminatedMultiline,
            ));
        }
        line_start = line_end + 1;
    };
    let margin_text = &text[close_start..close_end - 3];
    if let Some(tab) = margin_text.find('\t') {
        return Err(error(
            source,
            close_start + tab,
            close_start + tab + 1,
            diagnostics::Lexical::MultilineTab,
        ));
    }
    let margin = margin_text.len();
    let mut value = String::new();
    let mut holes = Vec::new();
    for (index, (from, to)) in lines.iter().copied().enumerate() {
        if index > 0 {
            value.push('\n');
        }
        let line = &text[from..to];
        if line.trim_matches([' ', '\t']).is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
        if let Some(tab) = line[..indent.min(margin)].find('\t') {
            return Err(error(
                source,
                from + tab,
                from + tab + 1,
                diagnostics::Lexical::MultilineTab,
            ));
        }
        if indent < margin {
            return Err(error(
                source,
                from,
                from + indent,
                diagnostics::Lexical::MultilineMargin,
            ));
        }
        decode_string(
            source,
            start,
            from + margin,
            Some(to),
            &mut value,
            &mut holes,
            interpolate,
        )?;
    }
    Ok((value, close_end, holes))
}
/// Decode a string literal's characters from `i`: escapes, holes and `$$`. A single-line literal
/// (`segment` is `None`) ends at its closing quote and returns the index after it; a line of a
/// multi-line literal ends at `segment`, and a quote inside it is an ordinary character.
fn decode_string(
    source: &SourceSnapshot,
    start: usize,
    mut i: usize,
    segment: Option<usize>,
    value: &mut String,
    holes: &mut Vec<StringHole>,
    interpolate: bool,
) -> Result<usize, Diagnostic> {
    let text = source.text();
    let bytes = text.as_bytes();
    loop {
        if segment.is_some_and(|end| i >= end) {
            return Ok(i);
        }
        if value.len() > MAX_STRING_BYTES {
            return Err(diagnostics::limit(
                span(source, start, i),
                "String literal bytes",
                MAX_STRING_BYTES,
                value.len(),
                "R012",
            ));
        }
        let Some(byte) = bytes.get(i) else {
            return Err(error(
                source,
                start,
                i,
                diagnostics::Lexical::UnterminatedString,
            ));
        };
        match byte {
            b'"' if segment.is_none() => return Ok(i + 1),
            b'\r' | b'\n' => {
                return Err(error(
                    source,
                    i,
                    i + 1,
                    diagnostics::Lexical::StringLineBreak,
                ));
            }
            b'\\' => {
                let escape = i;
                i += 1;
                let Some(byte) = bytes.get(i) else {
                    return Err(error(
                        source,
                        escape,
                        i,
                        diagnostics::Lexical::UnterminatedEscape,
                    ));
                };
                let ch = match byte {
                    b'"' => '"',
                    b'\\' => '\\',
                    b'n' => '\n',
                    b'r' => '\r',
                    b't' => '\t',
                    b'u' => {
                        i += 1;
                        if bytes.get(i) != Some(&b'{') {
                            return Err(error(
                                source,
                                escape,
                                i,
                                diagnostics::Lexical::UnicodeBraces,
                            ));
                        }
                        i += 1;
                        let digits = i;
                        while bytes.get(i).is_some_and(u8::is_ascii_hexdigit) {
                            i += 1;
                        }
                        if i == digits || i - digits > 6 || bytes.get(i) != Some(&b'}') {
                            return Err(error(
                                source,
                                escape,
                                i,
                                diagnostics::Lexical::UnicodeDigits,
                            ));
                        }
                        let scalar = u32::from_str_radix(&text[digits..i], 16)
                            .expect("validated hexadecimal scalar");
                        char::from_u32(scalar).ok_or_else(|| {
                            error(source, escape, i + 1, diagnostics::Lexical::UnicodeScalar)
                        })?
                    }
                    _ => {
                        let end = i + text[i..]
                            .chars()
                            .next()
                            .expect("escape character")
                            .len_utf8();
                        return Err(error(
                            source,
                            escape,
                            end,
                            diagnostics::Lexical::UnknownEscape,
                        ));
                    }
                };
                value.push(ch);
                i += 1;
            }
            b'$' if interpolate && bytes.get(i + 1) == Some(&b'$') => {
                value.push('$');
                i += 2;
            }
            b'$' if interpolate && bytes.get(i + 1) == Some(&b'{') => {
                let name_start = i + 2;
                let mut end = name_start;
                while bytes
                    .get(end)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                {
                    end += 1;
                }
                let name = &text[name_start..end];
                if !identifier(name) || bytes.get(end) != Some(&b'}') {
                    let close = text[i..]
                        .find(['}', '"', '\n'])
                        .map_or(end, |at| i + at + usize::from(bytes[i + at] == b'}'));
                    return Err(error(
                        source,
                        i,
                        close.max(i + 2),
                        diagnostics::Lexical::Hole,
                    ));
                }
                holes.push((value.len(), name.to_owned(), span(source, i, end + 1)));
                i = end + 1;
            }
            _ => {
                let ch = text[i..].chars().next().expect("literal character");
                value.push(ch);
                i += ch.len_utf8();
            }
        }
    }
}

pub fn lex(source: &SourceSnapshot) -> Result<Vec<Token>, Diagnostic> {
    lex_mode(source, false)
}
/// Lossless editor tokens may end inside an open delimiter. Compiler lexing is strict.
pub fn lex_for_editor(source: &SourceSnapshot) -> Result<Vec<Token>, Diagnostic> {
    lex_mode(source, true)
}
fn lex_mode(source: &SourceSnapshot, editor: bool) -> Result<Vec<Token>, Diagnostic> {
    let text = source.text();
    let bytes = text.as_bytes();
    let mut out: Vec<Token> = Vec::new();
    let mut i = 0;
    let mut line_start = true;
    let mut indents = vec![(0usize, span(source, 0, 0))];
    let mut delimiters = Vec::new();
    // Between `def` (or an anonymous `function(`) and the `=` that begins its body, a line
    // break continues the header, and each continuation line is indented deeper.
    let mut header = false;
    while i < bytes.len() {
        if out.len() >= MAX_TOKENS {
            return Err(diagnostics::limit(
                span(source, i, i),
                "source tokens",
                MAX_TOKENS,
                out.len() + 1,
                "R007",
            ));
        }
        // A declaration or an unambiguous enclosing statement ends recovery
        // for an unfinished editor call. Argument labels and multiline
        // expressions retain ordinary delimiter-aware lexing.
        if editor && line_start && !delimiters.is_empty() {
            let width = bytes[i..].iter().take_while(|byte| **byte == b' ').count();
            let next = &text[i + width..];
            let begins = |words: &[&str]| {
                words.iter().any(|word| {
                    next.strip_prefix(word)
                        .is_some_and(|rest| rest.starts_with(' '))
                })
            };
            let mut words = next
                .lines()
                .next()
                .unwrap_or_default()
                .split_ascii_whitespace();
            let first = words.next().unwrap_or_default();
            let second = words.next().unwrap_or_default();
            let comparison = (first == "for" && records::capital(second))
                || (records::capital(first) && second == "supports");
            let declaration = width == 0
                && (begins(&[
                    "def", "public", "type", "closed", "alias", "rule", "noun", "members", "A",
                    "An", "domain", "import",
                ]) || comparison);
            let statement = width <= indents.last().expect("base indent").0
                && begins(&["let", "return", "yield", "perform"]);
            if declaration || statement {
                delimiters.clear();
                let mut boundary = None;
                for (index, token) in out.iter().enumerate().rev() {
                    match token.kind {
                        Kind::Space if text[token.span.range()].contains(['\r', '\n']) => {
                            boundary = Some(index)
                        }
                        Kind::Space | Kind::Comment => {}
                        _ => break,
                    }
                }
                if let Some(index) = boundary {
                    out[index].kind = Kind::Newline;
                }
            }
        }
        if line_start && delimiters.is_empty() && header {
            let start = i;
            let width = bytes[i..].iter().take_while(|byte| **byte == b' ').count();
            let blank = matches!(bytes.get(i + width), None | Some(b'#' | b'\r' | b'\n'));
            if !blank && width <= indents.last().expect("base indent").0 {
                return Err(error(
                    source,
                    start,
                    i + width,
                    diagnostics::Lexical::HeaderContinuation,
                ));
            }
            // A statement never continues a header, so a header that reaches one has lost its
            // `=`: the error is at the end of the header, not at the next declaration.
            let first = text[i + width..]
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or_default();
            if !blank
                && matches!(
                    first,
                    "let" | "return" | "yield" | "when" | "perform" | "for"
                )
            {
                let end = text[..start].trim_end().len();
                return Err(error(
                    source,
                    end.saturating_sub(1),
                    end,
                    diagnostics::Lexical::HeaderEquals,
                ));
            }
        }
        if line_start && delimiters.is_empty() && !header {
            let start = i;
            while bytes.get(i) == Some(&b' ') {
                i += 1;
            }
            if i > start {
                out.push(Token {
                    kind: Kind::Space,
                    span: span(source, start, i),
                });
            }
            if i == bytes.len() {
                break;
            }
            if !matches!(bytes[i], b'#' | b'\r' | b'\n') {
                let width = i - start;
                if width > indents.last().expect("base indent").0 {
                    if indents.len() >= MAX_DEPTH {
                        return Err(diagnostics::limit(
                            span(source, start, i),
                            "indentation levels",
                            MAX_DEPTH - 1,
                            indents.len(),
                            "R007",
                        ));
                    }
                    indents.push((width, span(source, start, i)));
                    out.push(Token {
                        kind: Kind::Indent,
                        span: span(source, i, i),
                    });
                } else {
                    let enclosing = indents.clone();
                    while width < indents.last().expect("base indent").0 {
                        indents.pop();
                        out.push(Token {
                            kind: Kind::Dedent,
                            span: span(source, i, i),
                        });
                    }
                    if width != indents.last().expect("base indent").0 {
                        return Err(diagnostics::indentation(
                            span(source, start, i),
                            width,
                            &enclosing,
                        ));
                    }
                }
            }
        }
        line_start = false;
        let start = i;
        let kind = match bytes[i] {
            b'\t' => return Err(error(source, i, i + 1, diagnostics::Lexical::Tab)),
            b' ' => {
                while bytes.get(i) == Some(&b' ') {
                    i += 1;
                }
                Kind::Space
            }
            b'#' => {
                while i < bytes.len() && !matches!(bytes[i], b'\r' | b'\n') {
                    if bytes[i] == b'\t' {
                        return Err(error(source, i, i + 1, diagnostics::Lexical::Tab));
                    }
                    i += 1;
                }
                Kind::Comment
            }
            b'\r' | b'\n' => {
                i += 1;
                if bytes[start] == b'\r' && bytes.get(i) == Some(&b'\n') {
                    i += 1;
                }
                line_start = true;
                if delimiters.is_empty() && !header {
                    Kind::Newline
                } else {
                    Kind::Space
                }
            }
            b'0'..=b'9' => {
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric()
                        || matches!(bytes[i], b'_' | b'.')
                        || (matches!(bytes[i], b'+' | b'-')
                            && i > start
                            && matches!(bytes[i - 1], b'e' | b'E')
                            && text[start..i].contains('.')))
                {
                    i += 1;
                }
                let raw = &text[start..i];
                if raw.len() > MAX_LITERAL_DIGITS {
                    return Err(diagnostics::limit(
                        span(source, start, i),
                        "numeric literal characters",
                        MAX_LITERAL_DIGITS,
                        raw.len(),
                        "R009",
                    ));
                }
                if raw.contains('.') {
                    if !valid_decimal(raw) {
                        return Err(error(source, start, i, diagnostics::Lexical::Decimal));
                    }
                    Kind::Number(raw.into())
                } else {
                    let (digits, radix) = raw.strip_prefix("0x").map_or((raw, 10), |s| (s, 16));
                    if !valid_digits(digits, radix) {
                        return Err(error(source, start, i, diagnostics::Lexical::Integer));
                    }
                    let duration = if radix == 10 && bytes.get(i) == Some(&b' ') {
                        [
                            "nanoseconds",
                            "nanosecond",
                            "microseconds",
                            "microsecond",
                            "milliseconds",
                            "millisecond",
                            "seconds",
                            "second",
                            "minutes",
                            "minute",
                            "hours",
                            "hour",
                            "days",
                            "day",
                            "weeks",
                            "week",
                        ]
                        .into_iter()
                        .find(|unit| {
                            text[i + 1..].starts_with(unit)
                                && bytes
                                    .get(i + 1 + unit.len())
                                    .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_')
                        })
                    } else {
                        None
                    };
                    if let Some(unit) = duration {
                        i += 1 + unit.len();
                        Kind::Deferred(Box::new(DeferredLiteral {
                            milestone: 5,
                            origin: source
                                .fragment(span(source, start, i))
                                .expect("validated token"),
                            bindings: vec![],
                            value: raw.into(),
                            kind: unit.into(),
                        }))
                    } else {
                        Kind::Integer(raw.into())
                    }
                }
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let word = &text[start..i];
                if word == "literal" && bytes.get(i) == Some(&b' ') {
                    let quote = i + bytes[i..].iter().take_while(|b| **b == b' ').count();
                    if bytes.get(quote) == Some(&b'"') {
                        return Err(error(
                            source,
                            i,
                            quote,
                            diagnostics::Lexical::LiteralSeparation,
                        ));
                    }
                }
                if word == "literal" && bytes.get(i) == Some(&b'"') {
                    let (value, end, _) = if text[i..].starts_with("\"\"\"") {
                        multiline_literal(source, i, false)?
                    } else {
                        string_literal(source, i, false)?
                    };
                    i = end;
                    Kind::String(value)
                } else if ["json", "html", "markdown", "jsx"].contains(&word)
                    && text[i..].starts_with("\"\"\"")
                {
                    let body_start = i + 3;
                    let Some(length) = text[body_start..].find("\"\"\"") else {
                        return Err(error(
                            source,
                            start,
                            bytes.len(),
                            diagnostics::Lexical::NativeLiteral,
                        ));
                    };
                    i = body_start + length + 3;
                    if length > MAX_STRING_BYTES {
                        if word == "json" {
                            return Err(diagnostics::limit(
                                span(source, start, i),
                                "JSON literal bytes",
                                MAX_STRING_BYTES,
                                length,
                                "R059",
                            ));
                        }
                        let mut diagnostic = diagnostics::limit(
                            span(source, start, i),
                            "native-format literal bytes",
                            MAX_STRING_BYTES,
                            length,
                            "R007",
                        );
                        diagnostic.code = "E_PARSE";
                        return Err(diagnostic);
                    }
                    Kind::Deferred(Box::new(DeferredLiteral {
                        milestone: 6,
                        origin: source
                            .fragment(span(source, body_start, body_start + length))
                            .expect("validated body"),
                        bindings: vec![],
                        kind: word.into(),
                        value: text[body_start..body_start + length].into(),
                    }))
                } else {
                    Kind::Word(word.into())
                }
            }
            b'`' => {
                i += 1;
                let content = i;
                while i < bytes.len() && !matches!(bytes[i], b'`' | b'\n' | b'\r') {
                    i += 1;
                }
                if bytes.get(i) != Some(&b'`') {
                    return Err(error(
                        source,
                        start,
                        i,
                        diagnostics::Lexical::UnterminatedPhrase,
                    ));
                }
                let raw = &text[content..i];
                if raw.is_empty()
                    || raw.starts_with(' ')
                    || raw.ends_with(' ')
                    || raw
                        .split(' ')
                        .filter(|p| !p.is_empty())
                        .any(|p| !identifier(p))
                    || raw
                        .bytes()
                        .any(|b| !b.is_ascii_alphanumeric() && b != b'_' && b != b' ')
                {
                    return Err(error(
                        source,
                        start,
                        i + 1,
                        diagnostics::Lexical::InvalidPhrase,
                    ));
                }
                let name = raw
                    .split(' ')
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                i += 1;
                Kind::Phrase(name)
            }
            b'(' | b'[' | b'{' => {
                delimiters.push((bytes[i], i));
                if delimiters.len() >= MAX_DEPTH {
                    return Err(diagnostics::limit(
                        span(source, i, i + 1),
                        "delimiter nesting levels",
                        MAX_DEPTH - 1,
                        delimiters.len(),
                        "R007",
                    ));
                }
                i += 1;
                Kind::Symbol(bytes[start] as char)
            }
            b')' | b']' | b'}' => {
                let expected = match bytes[i] {
                    b')' => b'(',
                    b']' => b'[',
                    _ => b'{',
                };
                let open = delimiters.pop();
                if open.map(|(byte, _)| byte) != Some(expected) {
                    return Err(diagnostics::delimiter(
                        source,
                        span(source, i, i + 1),
                        open,
                        Some(bytes[i]),
                    ));
                }
                i += 1;
                Kind::Symbol(bytes[start] as char)
            }
            b'=' | b'!' | b'<' | b'>' if bytes.get(i + 1) == Some(&b'=') => {
                i += 2;
                Kind::Compare(match bytes[start] {
                    b'=' => "==",
                    b'!' => "!=",
                    b'<' => "<=",
                    _ => ">=",
                })
            }
            b'+' | b'-' | b'*' | b'/' | b'=' | b'<' | b'>' | b':' | b',' | b'.' | b'?' | b'%' => {
                i += 1;
                Kind::Symbol(bytes[start] as char)
            }
            b'\'' if bytes.get(i + 1) == Some(&b's') => {
                i += 2;
                Kind::Possessive
            }
            b'"' => {
                let (value, end, holes) = if text[i..].starts_with("\"\"\"") {
                    multiline_literal(source, start, true)?
                } else {
                    string_literal(source, start, true)?
                };
                i = end;
                if holes.is_empty() {
                    Kind::String(value)
                } else {
                    let mut parts = Vec::new();
                    let mut from = 0;
                    for (at, name, place) in holes {
                        if at > from {
                            parts.push(TemplatePart::Text(value[from..at].to_owned()));
                        }
                        parts.push(TemplatePart::Hole(name, place));
                        from = at;
                    }
                    if from < value.len() {
                        parts.push(TemplatePart::Text(value[from..].to_owned()));
                    }
                    Kind::Template(parts)
                }
            }
            _ => {
                let end = i + text[i..]
                    .chars()
                    .next()
                    .expect("nonempty suffix")
                    .len_utf8();
                return Err(error(source, i, end, diagnostics::Lexical::Character));
            }
        };
        match &kind {
            Kind::Word(word) if word == "def" => {
                let previous = out
                    .iter()
                    .rev()
                    .find(|token| !matches!(token.kind, Kind::Space | Kind::Comment));
                header = previous.is_none_or(|token| {
                    matches!(&token.kind, Kind::Newline | Kind::Indent | Kind::Dedent)
                        || matches!(&token.kind, Kind::Word(word) if word == "public")
                });
            }
            Kind::Word(word) if word == "function" && bytes.get(i) == Some(&b'(') => header = true,
            Kind::Symbol('=') if delimiters.is_empty() => header = false,
            _ => {}
        }
        out.push(Token {
            kind,
            span: span(source, start, i),
        });
    }
    if !delimiters.is_empty() && !editor {
        return Err(diagnostics::delimiter(
            source,
            span(source, i, i),
            delimiters.pop(),
            None,
        ));
    }
    out.push(Token {
        kind: Kind::Newline,
        span: span(source, i, i),
    });
    while indents.len() > 1 {
        indents.pop();
        out.push(Token {
            kind: Kind::Dedent,
            span: span(source, i, i),
        });
    }
    out.push(Token {
        kind: Kind::Eof,
        span: span(source, i, i),
    });
    Ok(out)
}
fn identifier(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_lowercase() || *b == b'_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn reserved(name: &str) -> bool {
    [
        "it",
        "its",
        "their",
        "true",
        "false",
        "return",
        "let",
        "when",
        "then",
        "otherwise",
        "def",
        "call",
        "function",
        "perform",
        "absent",
        "present",
        "perfect",
        "imperfect",
        "not",
        "and",
        "or",
    ]
    .contains(&name)
}

/// Parse exactly one type, such as a native declaration's source type (Design
/// 61 section 2). Layout tokens are ignored; any text after the type is an error.
pub fn parse_type(source: &SourceSnapshot) -> Result<Type, Diagnostic> {
    let tokens = lex(source)?
        .into_iter()
        .filter(|token| {
            !matches!(
                token.kind,
                Kind::Space | Kind::Comment | Kind::Newline | Kind::Indent | Kind::Dedent
            )
        })
        .collect();
    let mut parser = Parser {
        tokens,
        pos: 0,
        editor: false,
        legacy_record_fields: false,
        recovered: Vec::new(),
        holes: 0,
        rule_predicate: false,
    };
    let ty = parser.ty()?;
    if parser.current().kind != Kind::Eof {
        return Err(parser.grammar(diagnostics::Grammar::TypeEnd));
    }
    Ok(ty)
}

pub fn parse(source: &SourceSnapshot) -> Result<Module, Vec<Diagnostic>> {
    let result = parse_recovering(source);
    if result.diagnostics.is_empty() {
        Ok(result.module)
    } else {
        Err(result.diagnostics)
    }
}
pub fn parse_recovering(source: &SourceSnapshot) -> Parsed {
    parse_mode(source, false, false)
}
/// Retain declarations and preceding statements around an incomplete editor statement.
/// This syntax-only result must not be passed to compilation as accepted source.
pub fn parse_for_editor(source: &SourceSnapshot) -> Parsed {
    parse_mode(source, true, false)
}
/// Admit the preceding record-field spelling for source migration and formatting.
/// Its result must pass the strict parser before compilation.
pub fn parse_for_formatting(source: &SourceSnapshot) -> Parsed {
    parse_mode(source, false, true)
}
fn parse_mode(source: &SourceSnapshot, editor: bool, legacy_record_fields: bool) -> Parsed {
    let tokens = match lex_mode(source, editor) {
        Ok(t) => t,
        Err(e) => {
            return Parsed {
                module: Module::default(),
                diagnostics: vec![e],
                complete: None,
            };
        }
    };
    let significant = tokens
        .iter()
        .filter(|t| !matches!(t.kind, Kind::Space | Kind::Comment))
        .cloned()
        .collect();
    let mut parser = Parser {
        tokens: significant,
        pos: 0,
        editor,
        legacy_record_fields,
        recovered: Vec::new(),
        holes: 0,
        rule_predicate: false,
    };
    let mut functions = Vec::new();
    let mut records = Vec::new();
    let mut variants = Vec::new();
    let mut comparisons = Vec::new();
    let mut aliases = Vec::new();
    let mut domain = None;
    let mut domain_origin = None;
    let mut imports = Vec::new();
    let mut public = std::collections::BTreeSet::new();
    let mut constants = Vec::new();
    let mut declarations_started = false;
    let mut rules = Vec::new();
    let mut nouns = Vec::new();
    let mut members = Vec::new();
    let mut diagnostics = Vec::new();
    parser.newlines();
    while parser.current().kind != Kind::Eof {
        let before = parser.pos;
        let exported = parser.word("public");
        if exported {
            parser.bump();
        }
        let counts = (
            functions.len(),
            records.len(),
            variants.len(),
            aliases.len(),
            rules.len(),
            nouns.len(),
            members.len(),
        );
        let header = parser.word("domain") || parser.word("import");
        let declaration = if exported
            && (header
                || parser.word("let")
                || parser.comparison_start()
                || parser.comparison_group_start())
        {
            Err(parser.grammar(diagnostics::Grammar::PublicDeclaration))
        } else if header && declarations_started {
            Err(parser.grammar(diagnostics::Grammar::HeaderOrder))
        } else if parser.word("import") {
            parser.import_declaration().map(|v| imports.push(v))
        } else if parser.word("domain") && !imports.is_empty() {
            Err(parser.grammar(diagnostics::Grammar::DomainOrder))
        } else if parser.word("domain") {
            parser.domain_declaration().and_then(|(name, span)| {
                if domain.is_some() {
                    let mut d = parser.grammar_at(
                        diagnostics::Grammar::DuplicateDomain,
                        parser.tokens[before].span,
                        "E_PARSE",
                        "R007",
                    );
                    if let Some(span) = domain_origin {
                        d.labels.push(rava_source::Label {
                            span,
                            message: "The module's first domain is declared here.".into(),
                            primary: false,
                        });
                    }
                    Err(d)
                } else {
                    domain_origin = Some(span);
                    domain = Some(name);
                    Ok(())
                }
            })
        } else if parser.word("let") {
            parser.constant_declaration().map(|v| constants.push(v))
        } else if parser.word("rule") {
            parser.rule_declaration().map(|v| rules.push(v))
        } else if parser.word("noun") {
            parser.noun_declaration().map(|v| nouns.push(v))
        } else if parser.word("members") {
            parser.members_declaration().map(|v| members.push(v))
        } else if parser.word("A") || parser.word("An") {
            parser.sentence_declaration().map(|v| rules.push(v))
        } else if parser.word("alias") {
            parser.alias_declaration().map(|a| aliases.push(a))
        } else if parser.nominal_start() {
            parser.nominal_declaration().map(|(declaration, clauses)| {
                match declaration {
                    concepts::ParsedNominal::Record(record) => records.push(record),
                    concepts::ParsedNominal::Variant(variant) => variants.push(variant),
                }
                comparisons.extend(clauses);
            })
        } else if parser.comparison_start() {
            parser
                .standalone_comparison()
                .map(|clause| comparisons.push(clause))
        } else if parser.comparison_group_start() {
            parser
                .grouped_comparisons()
                .map(|clauses| comparisons.extend(clauses))
        } else {
            parser.function().map(|f| functions.push(f))
        };
        if !header {
            declarations_started = true;
        }
        match declaration {
            Ok(()) => {
                if exported {
                    if functions.len() > counts.0 {
                        public.insert(format!("value:{}", functions.last().unwrap().name));
                    }
                    if records.len() > counts.1 {
                        public.insert(format!("type:{}", records.last().unwrap().name));
                    }
                    if variants.len() > counts.2 {
                        public.insert(format!("type:{}", variants.last().unwrap().name));
                    }
                    if aliases.len() > counts.3 {
                        public.insert(format!("type:{}", aliases.last().unwrap().name));
                    }
                    if rules.len() > counts.4 {
                        public.insert(format!("rule:{}", rules.last().unwrap().name));
                    }
                    if nouns.len() > counts.5 {
                        public.insert(format!("noun:{}", nouns.last().unwrap().name));
                    }
                    if members.len() > counts.6 {
                        public.insert(format!("members:{}", members.last().unwrap().name));
                    }
                }
            }
            Err(e) => {
                diagnostics.push(e);
                if diagnostics.len() >= MAX_DIAGNOSTICS {
                    break;
                }
                while parser.current().kind != Kind::Eof {
                    if parser.pos > before
                        && (parser.word("def")
                            || parser.word("type")
                            || parser.word("alias")
                            || parser.word("import")
                            || parser.word("let")
                            || parser.word("domain")
                            || parser.word("public")
                            || parser.word("rule")
                            || parser.word("noun")
                            || parser.word("members")
                            || parser.word("A")
                            || parser.word("An")
                            || parser.nominal_start()
                            || parser.comparison_start()
                            || parser.comparison_group_start())
                        && source
                            .position(parser.current().span.range().start)
                            .is_ok_and(|p| p.byte_column == 1)
                    {
                        break;
                    }
                    parser.bump();
                }
            }
        }
        parser.newlines();
        if rules.len() + nouns.len() + members.len() > 3072 {
            diagnostics.push(parser.limit(
                "narrative declarations",
                3072,
                rules.len() + nouns.len() + members.len(),
            ));
            break;
        }
        if variants.len() > 1024 {
            diagnostics.push(parser.limit("variant declarations", 1024, variants.len()));
            break;
        }
        if records.len() > 1024 {
            diagnostics.push(parser.limit("record declarations", 1024, records.len()));
            break;
        }
        if functions.len() > 1024 {
            diagnostics.push(parser.limit("function declarations", 1024, functions.len()));
            break;
        }
    }
    diagnostics.extend(parser.recovered);
    diagnostics.truncate(MAX_DIAGNOSTICS);
    let module = Module {
        imports,
        public,
        constants,
        rules,
        nouns,
        members,
        aliases,
        domain,
        domain_span: domain_origin,
        variants,
        records,
        comparisons,
        functions,
        tokens,
    };
    Parsed {
        complete: (!editor && diagnostics.is_empty()).then(|| CompleteModule(module.clone())),
        module,
        diagnostics,
    }
}
struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    editor: bool,
    legacy_record_fields: bool,
    recovered: Vec<Diagnostic>,
    holes: usize,
    rule_predicate: bool,
}
impl Parser {
    fn current(&self) -> &Token {
        &self.tokens[self.pos]
    }
    fn bump(&mut self) -> Token {
        let t = self.current().clone();
        if t.kind != Kind::Eof {
            self.pos += 1;
        }
        t
    }
    fn word(&self, s: &str) -> bool {
        matches!(&self.current().kind,Kind::Word(w) if w==s)
    }
    fn symbol(&self, s: char) -> bool {
        self.current().kind == Kind::Symbol(s)
    }

    fn limit(&self, resource: &str, maximum: usize, observed: usize) -> Diagnostic {
        diagnostics::limit(self.current().span, resource, maximum, observed, "R007")
    }

    fn expect_word(&mut self, s: &str) -> Result<Token, Diagnostic> {
        if self.word(s) {
            Ok(self.bump())
        } else {
            Err(self.expected(Kind::Word(s.into())))
        }
    }
    fn expect(&mut self, k: Kind) -> Result<Token, Diagnostic> {
        if self.current().kind == k {
            Ok(self.bump())
        } else {
            Err(self.expected(k))
        }
    }
    fn newlines(&mut self) {
        while self.current().kind == Kind::Newline {
            self.bump();
        }
    }
    fn ordinary(&mut self) -> Result<(String, Span), Diagnostic> {
        let t = self.bump();
        if let Kind::Word(name) = t.kind
            && identifier(&name)
            && !reserved(&name)
        {
            return Ok((name, t.span));
        }
        Err(self.grammar_at(
            diagnostics::Grammar::OrdinaryName,
            t.span,
            "E_SCOPE",
            "R017",
        ))
    }
    fn phrase(&mut self, declaration: bool) -> Result<(String, Span), Diagnostic> {
        let start = self.current().span;
        if let Kind::Phrase(name) = &self.current().kind {
            let name = name.clone();
            self.bump();
            return Ok((name, start));
        }
        let prefix = if declaration {
            String::new()
        } else {
            self.module_prefix()?
        };
        let mut parts = Vec::new();
        let mut end = start;
        if let Kind::Phrase(name) = self.current().kind.clone() {
            end = self.bump().span;
            return Ok((prefix + &name, joined(start, end)));
        }
        while let Kind::Word(name) = &self.current().kind {
            if declaration && name == "with" {
                break;
            }
            if !identifier(name) {
                return Err(self.grammar(diagnostics::Grammar::FunctionPhrase));
            }
            parts.push(name.clone());
            end = self.bump().span;
        }
        if parts.is_empty() {
            return Err(self.grammar(diagnostics::Grammar::FunctionPhrase));
        }
        Ok((prefix + &parts.join(" "), joined(start, end)))
    }
    fn ty(&mut self) -> Result<Type, Diagnostic> {
        self.named_type(0)
    }
    fn function(&mut self) -> Result<Function, Diagnostic> {
        if !self.word("def") {
            return Err(self.grammar(diagnostics::Grammar::Declaration));
        }
        self.bump();
        let (name, start) = self.phrase(true)?;
        let generics = self.generic_parameters()?;
        self.function_tail(name, start, generics, 0)
    }
    fn suite(&mut self, nesting: usize) -> Result<(Vec<Statement>, Span), Diagnostic> {
        if nesting >= MAX_DEPTH {
            return Err(self.limit("statement nesting levels", MAX_DEPTH - 1, nesting));
        }
        self.expect(Kind::Newline)?;
        self.newlines();
        self.expect(Kind::Indent)?;
        self.newlines();
        let mut statements = Vec::new();
        while !matches!(self.current().kind, Kind::Dedent | Kind::Eof) {
            let statement = (|| -> Result<Statement, Diagnostic> {
                let statement = if self.word("return") {
                    self.bump();
                    Statement::Return(self.rhs(nesting)?)
                } else if self.word("yield") {
                    self.bump();
                    Statement::Yield(self.rhs(nesting)?)
                } else if self.word("perform") {
                    self.bump();
                    Statement::Perform(self.rhs(nesting)?)
                } else if self.word("let") {
                    self.bump();
                    let (name, span) = self.ordinary()?;
                    let annotation = if self.word("as") {
                        self.bump();
                        Some(self.ty()?)
                    } else {
                        None
                    };
                    self.expect_word("be")?;
                    Statement::Let {
                        name,
                        span,
                        annotation,
                        value: self.rhs(nesting)?,
                    }
                } else if self.word("for") {
                    Statement::ForEach(Box::new(self.for_each(nesting + 1)?))
                } else if self.word("when") {
                    Statement::Match(self.match_block(nesting)?)
                } else if self.word("skip")
                    || self.word("stop")
                    || self.word("next")
                    || self.word("finish")
                {
                    let token = self.bump();
                    let kind = match &token.kind {
                        Kind::Word(word) if word == "skip" => LoopExit::Skip,
                        Kind::Word(word) if word == "stop" => LoopExit::Stop,
                        Kind::Word(word) if word == "next" => LoopExit::Next,
                        _ => LoopExit::Finish,
                    };
                    let value = if matches!(kind, LoopExit::Next | LoopExit::Finish) {
                        self.expect_word("with")?;
                        Some(self.expr(0, nesting + 1)?)
                    } else {
                        None
                    };
                    self.expect(Kind::Newline)?;
                    Statement::LoopExit {
                        kind,
                        value,
                        span: token.span,
                    }
                } else {
                    let mut diagnostic = self.grammar(diagnostics::Grammar::StatementProfile);
                    if let Some((message, note)) = self.statement_hint() {
                        diagnostic.message = message.into();
                        diagnostic.notes.insert(0, note);
                    }
                    return Err(diagnostic);
                };
                Ok(statement)
            })();
            match statement {
                Ok(statement) => statements.push(statement),
                Err(error) if self.editor => {
                    if self.recovered.len() < MAX_DIAGNOSTICS {
                        self.recovered.push(error);
                    }
                    while !matches!(
                        self.current().kind,
                        Kind::Newline | Kind::Dedent | Kind::Eof
                    ) {
                        self.bump();
                    }
                }
                Err(error) => return Err(error),
            }
            self.newlines();
        }
        let end = if self.editor && self.current().kind == Kind::Eof {
            self.current().span
        } else {
            self.expect(Kind::Dedent)?.span
        };
        if statements.is_empty() && !self.editor {
            return Err(self.grammar(diagnostics::Grammar::Statement));
        }
        Ok((statements, end))
    }

    fn match_block(&mut self, nesting: usize) -> Result<Expr, Diagnostic> {
        if nesting >= MAX_DEPTH {
            return Err(self.limit("match nesting levels", MAX_DEPTH - 1, nesting));
        }
        let start = self.expect_word("when")?.span;
        if self.current().kind == Kind::Newline {
            return self.condition_block(start, nesting);
        }
        let subject = self.expr(0, nesting + 1)?;
        self.match_after(start, subject, nesting)
    }

    /// `when` with no subject lists conditions, each followed by `then` and its block, and
    /// ends with a required `otherwise`. The first true condition's block runs, and later
    /// conditions are not evaluated. It is the match of `()` whose arms are guarded
    /// `anything` patterns, so it needs no construct of its own after parsing.
    fn condition_block(&mut self, start: Span, nesting: usize) -> Result<Expr, Diagnostic> {
        self.match_arms(start, Expr::new(ExprKind::Unit, start), nesting, true)
    }

    fn scalar_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let start = self.current().span;
        if self.word("has") {
            return self.field_pattern();
        }
        self.expect_word("is")?;
        let token = self.bump();
        if token.kind == Kind::Word("anything".into()) {
            return Ok(Pattern {
                kind: PatternKind::Anything,
                span: joined(start, token.span),
            });
        }
        if token.kind == Kind::Word("empty".into()) {
            return Ok(Pattern {
                kind: PatternKind::Empty,
                span: joined(start, token.span),
            });
        }
        self.pattern_after(token, start, 0)
    }

    /// The pattern at a payload or pair position (Design 117): `_`, a name, or
    /// any pattern a subject takes after `is`, nested to any depth.
    fn nested_pattern(&mut self, depth: usize) -> Result<Pattern, Diagnostic> {
        if depth >= MAX_DEPTH {
            return Err(self.limit("pattern nesting levels", MAX_DEPTH - 1, depth));
        }
        let token = self.bump();
        if let Kind::Word(word) = &token.kind {
            if word == "_" {
                return Ok(Pattern {
                    kind: PatternKind::Anything,
                    span: token.span,
                });
            }
            // `empty` and `anything` stay ordinary names here: list and
            // wildcard words belong to the top of an arm.
            if identifier(word) && !reserved(word) {
                return Ok(Pattern::name(word.clone(), token.span));
            }
        }
        let span = token.span;
        self.pattern_after(token, span, depth)
    }

    /// A constructor, pair or literal pattern whose first token is `token`.
    fn pattern_after(
        &mut self,
        token: Token,
        start: Span,
        depth: usize,
    ) -> Result<Pattern, Diagnostic> {
        if let Kind::Word(name) = &token.kind
            && (records::capital(name)
                || ["present", "absent", "perfect", "imperfect"].contains(&name.as_str()))
        {
            return self.constructor_pattern(name.clone(), token.span, start, depth);
        }
        if token.kind == Kind::Symbol('(') && !self.symbol(')') {
            let left = self.nested_pattern(depth + 1)?;
            self.expect(Kind::Symbol(','))?;
            let right = self.nested_pattern(depth + 1)?;
            let end = self.expect(Kind::Symbol(')'))?.span;
            return Ok(Pattern {
                kind: PatternKind::Pair {
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span: joined(start, end),
            });
        }
        let mut end = token.span;
        let kind = match token.kind {
            Kind::Integer(raw) => ExprKind::Integer(raw),
            Kind::Number(raw) => ExprKind::Number(raw),
            Kind::String(value) => ExprKind::String(value),
            Kind::Word(word) if word == "true" || word == "false" => ExprKind::Bool(word == "true"),
            Kind::Symbol('(') => {
                end = self.expect(Kind::Symbol(')'))?.span;
                ExprKind::Unit
            }
            Kind::Symbol('-') => {
                let number = self.bump();
                let Kind::Integer(raw) = number.kind else {
                    return Err(self.grammar_at(
                        diagnostics::Grammar::NegativePattern,
                        number.span,
                        "E_PARSE",
                        "R023",
                    ));
                };
                end = number.span;
                ExprKind::Unary(
                    Unary::Negate,
                    Box::new(Expr {
                        kind: ExprKind::Integer(raw),
                        span: number.span,
                        depth: 1,
                        operator: None,
                    }),
                )
            }
            Kind::Word(word)
                if word.chars().next().is_some_and(char::is_uppercase)
                    || ["present", "absent", "perfect", "imperfect", "empty"]
                        .contains(&word.as_str()) =>
            {
                return Err(self.grammar_at(
                    diagnostics::Grammar::PatternProfile,
                    token.span,
                    "E_UNSUPPORTED_FEATURE",
                    "R023",
                ));
            }
            Kind::Word(word) if word == "_" && depth == 0 => {
                return Err(self.grammar_at(
                    diagnostics::Grammar::TopLevelWildcard,
                    token.span,
                    "E_PARSE",
                    "R023",
                ));
            }
            _ => {
                return Err(self.grammar_at(
                    diagnostics::Grammar::Pattern,
                    token.span,
                    "E_PARSE",
                    "R023",
                ));
            }
        };
        Ok(Pattern {
            kind: PatternKind::Literal(Expr {
                kind,
                span: joined(token.span, end),
                depth: 2,
                operator: None,
            }),
            span: joined(start, end),
        })
    }

    fn match_after(
        &mut self,
        start: Span,
        subject: Expr,
        nesting: usize,
    ) -> Result<Expr, Diagnostic> {
        self.match_arms(start, subject, nesting, false)
    }

    /// An arm's body: an indented block, or one `yield` or `return` on the arm's own line
    /// when its value has no block of its own.
    fn arm_body(&mut self, nesting: usize) -> Result<(Vec<Statement>, Span), Diagnostic> {
        if !self.word("yield") && !self.word("return") {
            return self.suite(nesting);
        }
        if nesting >= MAX_DEPTH {
            return Err(self.limit("statement nesting levels", MAX_DEPTH - 1, nesting));
        }
        let returns = self.word("return");
        self.bump();
        let first = self.current().span;
        let value = self.rhs(nesting)?;
        // A value whose block ended the arm (`yield when …` with indented arms) closed
        // with a dedent; that block goes under `then` on its own lines.
        if self.tokens[..self.pos]
            .iter()
            .rev()
            .find(|t| !matches!(t.kind, Kind::Space | Kind::Comment | Kind::Newline))
            .is_some_and(|t| t.kind == Kind::Dedent)
        {
            return Err(self.grammar_at(
                diagnostics::Grammar::InlineArmBlock,
                first,
                "E_PARSE",
                "R023",
            ));
        }
        let end = value.span;
        Ok((
            vec![if returns {
                Statement::Return(value)
            } else {
                Statement::Yield(value)
            }],
            end,
        ))
    }
    fn match_arms(
        &mut self,
        start: Span,
        subject: Expr,
        nesting: usize,
        conditions: bool,
    ) -> Result<Expr, Diagnostic> {
        self.expect(Kind::Newline)?;
        self.newlines();
        self.expect(Kind::Indent)?;
        self.newlines();
        let mut arms = Vec::new();
        while !matches!(self.current().kind, Kind::Dedent | Kind::Eof) {
            if arms.len() >= MAX_MATCH_ARMS {
                return Err(self.limit("match arms", MAX_MATCH_ARMS, arms.len() + 1));
            }
            let (pattern, guard, otherwise) = if self.word("otherwise") {
                if arms.is_empty() {
                    return Err(self.grammar(diagnostics::Grammar::MatchArm));
                }
                let span = self.bump().span;
                (
                    Pattern {
                        kind: PatternKind::Anything,
                        span,
                    },
                    None,
                    true,
                )
            } else if conditions {
                let condition = self.expr(0, nesting + 1)?;
                self.expect_word("then")?;
                (
                    Pattern {
                        kind: PatternKind::Anything,
                        span: condition.span,
                    },
                    Some(condition),
                    false,
                )
            } else {
                let pattern = self.scalar_pattern()?;
                let guard = if self.word("where") {
                    self.bump();
                    Some(self.expr(0, nesting + 1)?)
                } else {
                    None
                };
                self.expect_word("then")?;
                (pattern, guard, false)
            };
            let (statements, end) = self.arm_body(nesting + 1)?;
            let arm_span = joined(pattern.span, end);
            arms.push(MatchArm {
                pattern,
                guard,
                statements,
                span: arm_span,
            });
            self.newlines();
            if otherwise {
                break;
            }
        }
        if arms.is_empty() {
            return Err(self.grammar(diagnostics::Grammar::MatchArm));
        }
        if conditions && arms.last().is_some_and(|arm| arm.guard.is_some()) {
            return Err(self.grammar_at(
                diagnostics::Grammar::ConditionOtherwise,
                start,
                "E_PARSE",
                "R022",
            ));
        }
        let end = self.expect(Kind::Dedent)?.span;
        let depth = arms
            .iter()
            .flat_map(|a| {
                a.statements
                    .iter()
                    .map(Statement::depth)
                    .chain(a.guard.iter().map(|e| e.depth))
            })
            .chain([subject.depth])
            .max()
            .unwrap_or(0)
            + 1;
        if depth >= MAX_DEPTH {
            return Err(self.limit("match expression levels", MAX_DEPTH - 1, depth));
        }
        Ok(Expr {
            kind: ExprKind::Match {
                subject: Box::new(subject),
                arms,
            },
            span: joined(start, end),
            depth,
            operator: None,
        })
    }

    fn rhs(&mut self, nesting: usize) -> Result<Expr, Diagnostic> {
        if nesting >= MAX_DEPTH {
            return Err(self.limit("value block nesting levels", MAX_DEPTH - 1, nesting));
        }
        if self.word("from") {
            return self.query_expression(nesting + 1);
        }
        if self.word("function")
            && self
                .tokens
                .get(self.pos + 1)
                .is_some_and(|t| t.kind == Kind::Symbol('('))
        {
            let start = self.bump().span;
            let function = self.function_tail(String::new(), start, Vec::new(), nesting + 1)?;
            let span = function.span;
            return Ok(Expr::new(ExprKind::Lambda(Box::new(function)), span));
        }
        if self.word("repeat") {
            let start = self.bump().span;
            self.expect_word("with")?;
            let (state, state_span) = self.ordinary()?;
            self.expect_word("be")?;
            let initial = self.expr(0, nesting + 1)?;
            let (statements, end) = self.suite(nesting + 1)?;
            let depth = statements
                .iter()
                .map(Statement::depth)
                .chain([initial.depth])
                .max()
                .unwrap_or(0)
                + 1;
            if depth >= MAX_DEPTH {
                return Err(self.limit("repeat expression levels", MAX_DEPTH - 1, depth));
            }
            return Ok(Expr {
                kind: ExprKind::Repeat(Box::new(RepeatExpr {
                    state,
                    state_span,
                    initial: Box::new(initial),
                    statements,
                })),
                span: joined(start, end),
                depth,
                operator: None,
            });
        }
        if self.word("when") {
            let saved = self.pos;
            let start = self.bump().span;
            if self.current().kind == Kind::Newline {
                return self.condition_block(start, nesting);
            }
            let subject = self.expr(0, nesting + 1)?;
            if self.current().kind == Kind::Newline {
                return self.match_after(start, subject, nesting);
            }
            self.pos = saved;
        }
        if self.word("take") {
            let start = self.bump().span;
            let initial = self.expr(0, nesting + 1)?;
            self.expect(Kind::Newline)?;
            self.newlines();
            self.expect(Kind::Indent)?;
            self.newlines();
            let mut stages = Vec::new();
            while self.word("then") {
                self.bump();
                stages.push(self.rhs(nesting + 1)?);
                self.newlines();
            }
            self.expect_word("yield")?;
            let result = self.rhs(nesting + 1)?;
            self.newlines();
            let end = self.expect(Kind::Dedent)?.span;
            let depth = stages
                .iter()
                .map(|e| e.depth)
                .chain([initial.depth, result.depth])
                .max()
                .unwrap_or(1)
                + 1;
            if depth >= MAX_DEPTH {
                return Err(self.limit("pipeline expression levels", MAX_DEPTH - 1, depth));
            }
            Ok(Expr {
                kind: ExprKind::Pipeline {
                    initial: Box::new(initial),
                    stages,
                    result: Box::new(result),
                },
                span: joined(start, end),
                depth,
                operator: None,
            })
        } else {
            let result = self.expr(0, nesting)?;
            self.expect(Kind::Newline)?;
            Ok(result)
        }
    }
    fn expr(&mut self, min: u8, nesting: usize) -> Result<Expr, Diagnostic> {
        if nesting >= MAX_DEPTH {
            return Err(self.limit("expression nesting levels", MAX_DEPTH - 1, nesting));
        }
        if self.shared_comparison_start() {
            return Err(self.grammar(diagnostics::Grammar::ComparisonSubject));
        }
        let left = self.prefix(min, nesting)?;
        self.binary_tail(left, min, nesting)
    }
    fn prefix(&mut self, min: u8, nesting: usize) -> Result<Expr, Diagnostic> {
        if matches!(
            self.current().kind,
            Kind::Newline | Kind::Dedent | Kind::Eof | Kind::Symbol(')' | ']' | '}' | ',')
        ) || self.word("then")
            || self.word("otherwise")
        {
            return self.missing("expression", Vec::new());
        }
        let t = self.bump();
        let start = t.span;
        // Keep a single fallible result slot. Separate `?` temporaries for every
        // token branch make recursive parsing consume excessive debug-build stack.
        let left = match t.kind {
            Kind::Deferred(literal) => Ok(Expr::new(ExprKind::Deferred(literal), start)),
            Kind::String(value) => Ok(Expr::new(ExprKind::String(value), start)),
            Kind::Template(parts) => self.template_expression(parts, start),
            Kind::Integer(raw) => Ok(Expr::new(ExprKind::Integer(raw), start)),
            Kind::Number(raw) => Ok(Expr::new(ExprKind::Number(raw), start)),
            Kind::Word(s) if s == "true" || s == "false" => {
                Ok(Expr::new(ExprKind::Bool(s == "true"), start))
            }
            Kind::Word(s)
                if [
                    "all", "any", "none", "most", "at", "exactly", "more", "fewer",
                ]
                .contains(&s.as_str())
                    || s == "a" && (self.word("set") || self.word("dictionary"))
                    || s == "text"
                        && matches!(self.current().kind, Kind::String(_) | Kind::Template(_)) =>
            {
                self.narrative_atom(&s, start, min, nesting)
            }
            Kind::Word(s) if s == "when" => self.conditional_expression(start, min, nesting),
            Kind::Word(s) if s == "call" => self.call_expression(start, nesting),
            Kind::Word(s) if s == "not" => self.unary_expression(Unary::Not, start, min, nesting),
            Kind::Word(s) if s == "its" || s == "their" => self.subject_projection(start),
            Kind::Word(s) if s == "function" => self.function_reference(start),
            Kind::Word(s) if s == "extract" => self.extract_expression(start, nesting),
            Kind::Symbol('[') => self.list_expression(start, nesting),
            Kind::Word(s)
                if records::capital(&s)
                    || ["present", "absent", "perfect", "imperfect"].contains(&s.as_str()) =>
            {
                self.constructor_expression(s, start, min, nesting)
            }
            Kind::Word(s) => self.name_expression(s, start),
            Kind::Symbol(op @ ('+' | '-')) => self.unary_expression(
                if op == '-' {
                    Unary::Negate
                } else {
                    Unary::Plus
                },
                start,
                min,
                nesting,
            ),
            Kind::Symbol('(') => self.group_expression(start, nesting),
            _ => Err(self.grammar_at(diagnostics::Grammar::Expression, start, "E_PARSE", "R007")),
        }?;
        self.postfix_expression(left)
    }
    fn name_expression(&self, name: String, start: Span) -> Result<Expr, Diagnostic> {
        if [
            "take",
            "from",
            "repeat",
            "function",
            "all",
            "any",
            "none",
            "most",
            "present",
            "absent",
            "perfect",
            "imperfect",
            "extract",
            "its",
            "their",
        ]
        .contains(&name.as_str())
        {
            return Err(self.grammar_at(
                diagnostics::Grammar::ExpressionProfile,
                start,
                "E_UNSUPPORTED_FEATURE",
                "R002",
            ));
        }
        if !identifier(&name) || reserved(&name) && name != "it" {
            return Err(self.grammar_at(
                diagnostics::Grammar::Expression,
                start,
                "E_PARSE",
                "R007",
            ));
        }
        Ok(Expr::new(ExprKind::Name(name), start))
    }
    fn binary_tail(&mut self, mut left: Expr, min: u8, nesting: usize) -> Result<Expr, Diagnostic> {
        let mut compared = false;
        loop {
            if min <= 5 && (self.word("satisfies") || self.word("must") || self.word("should")) {
                if compared {
                    return Err(self.grammar(diagnostics::Grammar::ComparisonGrouping));
                }
                compared = true;
                let mode = if self.word("satisfies") {
                    self.bump();
                    RuleMode::Test
                } else if self.word("must") {
                    self.bump();
                    self.expect_word("satisfy")?;
                    RuleMode::Must
                } else {
                    self.bump();
                    self.expect_word("satisfy")?;
                    RuleMode::Should
                };
                let (rule, rule_span) = self.rule_reference()?;
                let span = joined(left.span, rule_span);
                left = Expr::new(
                    ExprKind::Narrative(Box::new(NarrativeExpr::Check {
                        value: left,
                        rule,
                        rule_span,
                        mode,
                    })),
                    span,
                );
                continue;
            }
            if let Some(problem) = self.misworded_comparison() {
                return Err(self.grammar(problem));
            }
            let Some((op, bp, count)) = self.operator() else {
                break;
            };
            if bp < min {
                break;
            }
            if bp == 5 && compared {
                return Err(self.grammar(diagnostics::Grammar::ComparisonGrouping));
            }
            if bp == 5 {
                compared = true;
            }
            let operators = (0..count).map(|_| self.bump()).collect::<Vec<_>>();
            let written = operators
                .iter()
                .filter_map(|token| match &token.kind {
                    Kind::Word(word) | Kind::Phrase(word) => Some(word.clone()),
                    Kind::Compare(symbol) => Some((*symbol).to_owned()),
                    Kind::Symbol(symbol) => Some(symbol.to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ");
            let mut right = if op == Binary::And && self.shared_comparison_start() {
                if !self.rule_predicate || !continues_rule_subject(&left) {
                    return Err(self.grammar(diagnostics::Grammar::ComparisonSubject));
                }
                let subject = Expr::new(
                    ExprKind::Name("it".into()),
                    self.current().span.start_anchor(),
                );
                self.binary_tail(subject, 5, nesting + 1)?
            } else {
                self.expr(bp + 1, nesting + 1)?
            };
            if let ExprKind::Missing(missing) = &mut right.kind {
                missing.role = "right operand".into();
                missing.anchor = operators.last().expect("operator token").span.end_anchor();
                missing.related_tokens = operators;
                right.span = missing.anchor;
                if let Some(d) = self.recovered.last_mut() {
                    d.labels[0].span = missing.anchor;
                }
            }
            let depth = left.depth.max(right.depth) + 1;
            if depth >= MAX_DEPTH {
                return Err(self.limit("expression tree levels", MAX_DEPTH - 1, depth));
            }
            left = Expr {
                span: joined(left.span, right.span),
                depth,
                operator: (!written.is_empty()).then(|| written.into_boxed_str()),
                kind: ExprKind::Binary(op, Box::new(left), Box::new(right)),
            };
        }
        if left.depth >= MAX_DEPTH {
            return Err(self.limit("expression tree levels", MAX_DEPTH - 1, left.depth));
        }
        Ok(left)
    }

    fn recover(&mut self, diagnostic: Diagnostic) -> Result<(), Diagnostic> {
        if self.recovered.len() >= MAX_DIAGNOSTICS {
            return Err(self.limit(
                "retained syntax diagnostics",
                MAX_DIAGNOSTICS,
                self.recovered.len() + 1,
            ));
        }
        self.recovered.push(diagnostic);
        Ok(())
    }

    fn missing(&mut self, role: &str, related_tokens: Vec<Token>) -> Result<Expr, Diagnostic> {
        if self.holes >= MAX_DIAGNOSTICS {
            return Err(self.limit("retained expression gaps", MAX_DIAGNOSTICS, self.holes + 1));
        }
        let anchor = self.current().span.start_anchor();
        let hole = self.holes;
        self.holes += 1;
        let mut diagnostic =
            self.grammar_at(diagnostics::Grammar::Expression, anchor, "E_PARSE", "R007");
        diagnostic
            .explanation
            .as_mut()
            .expect("syntax evidence")
            .fact(
                rava_source::diagnostic::FactValue::Insertion { expected: None },
                Some(anchor),
            );
        self.recovered.push(diagnostic);
        Ok(Expr::new(
            ExprKind::Missing(Box::new(MissingExpr {
                hole,
                role: role.into(),
                anchor,
                related_tokens,
            })),
            anchor,
        ))
    }
    fn call_expression(&mut self, start: Span, nesting: usize) -> Result<Expr, Diagnostic> {
        let (name, name_span) = self.phrase(false)?;
        self.expect(Kind::Symbol('('))?;
        let mut arguments = Vec::new();
        let mut depth = 1;
        while !self.symbol(')') {
            if self.editor
                && matches!(
                    self.current().kind,
                    Kind::Newline | Kind::Dedent | Kind::Eof
                )
            {
                break;
            }
            let t = self.bump();
            let Kind::Word(label) = t.kind else {
                return Err(self.grammar_at(
                    diagnostics::Grammar::Label,
                    t.span,
                    "E_PARSE",
                    "R007",
                ));
            };
            if !identifier(&label) {
                return Err(self.grammar_at(
                    diagnostics::Grammar::Label,
                    t.span,
                    "E_PARSE",
                    "R016",
                ));
            }
            self.expect(Kind::Symbol(':'))?;
            let value = self.expr(0, nesting + 1)?;
            depth = depth.max(value.depth + 1);
            arguments.push(Argument {
                label,
                span: t.span,
                value,
            });
            if arguments.len() > 64 {
                return Err(self.limit("call arguments", 64, arguments.len()));
            }
            if !self.symbol(',') {
                break;
            }
            self.bump();
        }
        let end = if self.editor
            && matches!(
                self.current().kind,
                Kind::Newline | Kind::Dedent | Kind::Eof
            ) {
            let at = self.current().span.start_anchor();
            let mut diagnostic = self.expected(Kind::Symbol(')'));
            for label in &mut diagnostic.labels {
                if label.primary {
                    label.span = at;
                }
            }
            if self.recovered.len() < MAX_DIAGNOSTICS {
                self.recovered.push(diagnostic);
            }
            at
        } else {
            self.expect(Kind::Symbol(')'))?.span
        };
        Ok(Expr {
            kind: ExprKind::Call {
                name,
                name_span: Box::new(name_span),
                arguments,
            },
            span: joined(start, end),
            depth,
            operator: None,
        })
    }
    fn conditional_expression(
        &mut self,
        start: Span,
        min: u8,
        nesting: usize,
    ) -> Result<Expr, Diagnostic> {
        if min != 0 {
            return Err(self.grammar_at(
                diagnostics::Grammar::ConditionalOperand,
                start,
                "E_PARSE",
                "R007",
            ));
        }
        let condition = self.expr(1, nesting + 1)?;
        self.expect_word("then")?;
        let yes = self.expr(0, nesting + 1)?;
        self.expect_word("otherwise")?;
        let no = self.expr(0, nesting + 1)?;
        let depth = condition.depth.max(yes.depth).max(no.depth) + 1;
        Ok(Expr {
            span: joined(start, no.span),
            depth,
            operator: None,
            kind: ExprKind::Conditional {
                condition: Box::new(condition),
                yes: Box::new(yes),
                no: Box::new(no),
            },
        })
    }
    fn word_at(&self, offset: usize, word: &str) -> bool {
        self.tokens
            .get(self.pos + offset)
            .is_some_and(|token| matches!(&token.kind, Kind::Word(value) if value == word))
    }

    // Only prefixes that cannot continue the existing ordinary binding `is`
    // identify an omitted subject. Signed short operands retain the old parse.
    fn shared_comparison_start(&self) -> bool {
        if !self.word("is") {
            return false;
        }
        match self.tokens.get(self.pos + 1).map(|token| &token.kind) {
            Some(Kind::Word(word)) => !matches!(
                word.as_str(),
                "is" | "plus"
                    | "minus"
                    | "times"
                    | "divided"
                    | "satisfies"
                    | "must"
                    | "should"
                    | "and"
                    | "or"
                    | "then"
                    | "otherwise"
            ),
            Some(
                Kind::Integer(_)
                | Kind::Number(_)
                | Kind::String(_)
                | Kind::Deferred(_)
                | Kind::Symbol('(' | '['),
            ) => true,
            _ => false,
        }
    }

    /// A comparison phrase Rava does not use, with the phrase it uses instead: each order
    /// relation has one phrase, and `more than` or `fewer than` count members.
    fn misworded_comparison(&self) -> Option<diagnostics::Grammar> {
        if !self.word("is") {
            return None;
        }
        let negated = usize::from(self.word_at(1, "not"));
        let phrase = |first: &str, second: &str| {
            self.word_at(1 + negated, first) && self.word_at(2 + negated, second)
        };
        let problem = match negated {
            1 if phrase("greater", "than") => diagnostics::Grammar::NegatedGreater,
            1 if phrase("less", "than") => diagnostics::Grammar::NegatedLess,
            1 if phrase("at", "least") => diagnostics::Grammar::NegatedAtLeast,
            1 if phrase("at", "most") => diagnostics::Grammar::NegatedAtMost,
            _ if phrase("more", "than") => diagnostics::Grammar::MoreThanValue,
            _ if phrase("fewer", "than") => diagnostics::Grammar::FewerThanValue,
            _ => return None,
        };
        Some(problem)
    }

    fn operator(&self) -> Option<(Binary, u8, usize)> {
        let result = match &self.current().kind {
            Kind::Symbol('+') => (Binary::Add, 7, 1),
            Kind::Symbol('-') => (Binary::Subtract, 7, 1),
            Kind::Symbol('*') => (Binary::Multiply, 9, 1),
            Kind::Symbol('/') => (Binary::Divide, 9, 1),
            Kind::Symbol('<') => (Binary::Less, 5, 1),
            Kind::Symbol('>') => (Binary::Greater, 5, 1),
            Kind::Compare("==") => (Binary::Equal, 5, 1),
            Kind::Compare("!=") => (Binary::Unequal, 5, 1),
            Kind::Compare("<=") => (Binary::LessEqual, 5, 1),
            Kind::Compare(">=") => (Binary::GreaterEqual, 5, 1),
            Kind::Word(s) => match s.as_str() {
                "plus" => (Binary::Add, 7, 1),
                "minus" => (Binary::Subtract, 7, 1),
                "times" => (Binary::Multiply, 9, 1),
                "divided"
                    if self
                        .tokens
                        .get(self.pos + 1)
                        .is_some_and(|t| t.kind == Kind::Word("by".into())) =>
                {
                    (Binary::Divide, 9, 2)
                }
                "and" => (Binary::And, 3, 1),
                "or" => (Binary::Or, 1, 1),
                "is" if self.word_at(1, "greater") && self.word_at(2, "than") => {
                    (Binary::Greater, 5, 3)
                }
                "is" if self.word_at(1, "less") && self.word_at(2, "than") => (Binary::Less, 5, 3),
                "is" if self.word_at(1, "at") && self.word_at(2, "least") => {
                    (Binary::GreaterEqual, 5, 3)
                }
                "is" if self.word_at(1, "at") && self.word_at(2, "most") => {
                    (Binary::LessEqual, 5, 3)
                }
                "is" => {
                    let unequal = self.word_at(1, "not");
                    let short = if unequal { 2 } else { 1 };
                    let count = if self.word_at(short, "equal") && self.word_at(short + 1, "to") {
                        short + 2
                    } else {
                        short
                    };
                    (
                        if unequal {
                            Binary::Unequal
                        } else {
                            Binary::Equal
                        },
                        5,
                        count,
                    )
                }
                _ => return None,
            },
            _ => return None,
        };
        Some(result)
    }
}

// Grouping extends a predicate's outer span before its direct subject. The
// zero-length subject of a continuation starts exactly at its operator instead.
fn continues_rule_subject(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Binary(Binary::And, left, right)
            if expression.span.range().start == left.span.range().start =>
        {
            continues_rule_subject(right)
        }
        ExprKind::Binary(
            Binary::Equal
            | Binary::Unequal
            | Binary::Less
            | Binary::LessEqual
            | Binary::Greater
            | Binary::GreaterEqual,
            left,
            _,
        ) => {
            expression.span.range().start == left.span.range().start
                && matches!(&left.kind, ExprKind::Name(name) if name == "it")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    fn src(s: &str) -> std::sync::Arc<SourceSnapshot> {
        SourceStore::default()
            .add("test.rava", s.as_bytes(), SourceLimit::default())
            .unwrap()
    }
    #[test]
    fn lossless_crlf_and_unicode_comments() {
        let s = src("# é😀\r\ndef main() ret Int =\r\n  return (6 +\r\n  1) times 7");
        let m = parse(&s).unwrap();
        let text: String = m
            .tokens
            .iter()
            .filter(|t| !t.span.range().is_empty())
            .map(|t| s.slice(t.span).unwrap())
            .collect();
        assert_eq!(text, s.text());
    }
    #[test]
    fn labels_phrases_and_conditionals() {
        assert!(parse(&src("def `first or zero`(for value of Int) ret Int =\n  return when not value < 0 then it otherwise 0\ndef main() ret Int =\n  return call first or zero(for: 42)\n")).is_ok());
    }
    #[test]
    fn rejects_bad_literals_and_delimiters() {
        for text in [
            "1__2",
            "0x",
            "12foo",
            "1 000",
            "1..2",
            "(1]",
            "(1",
            "1 < 2 < 3",
        ] {
            assert!(
                parse(&src(&format!("def main() ret Int =\n  return {text}"))).is_err(),
                "{text}"
            );
        }
    }
    #[test]
    fn valid_numbers() {
        for text in ["0xFF_FF", "1_000", "-123", "+42"] {
            assert!(parse(&src(&format!("def main() ret Int =\n  return {text}"))).is_ok());
        }
    }
    #[test]
    fn tabs_rejected() {
        for text in ["\t", "#\t", "def main() ret Int =\n  return\t1"] {
            assert_eq!(parse(&src(text)).unwrap_err()[0].code, "E_PARSE");
        }
    }
    #[test]
    fn empty_and_comments() {
        assert!(parse(&src("# empty\n\n")).unwrap().functions.is_empty());
    }
    #[test]
    fn recovery_reaches_later_declaration() {
        let p = parse_recovering(&src(
            "def bad() ret Int =\n  return +\ndef good() ret Int =\n  return 42\n",
        ));
        assert_eq!(p.diagnostics.len(), 1);
        assert_eq!(p.module.functions.len(), 2);
        assert_eq!(p.module.functions[0].name, "bad");
        assert_eq!(p.module.functions[1].name, "good");
        assert!(p.complete().is_none());
    }
    #[test]
    fn budgets_cover_delimiters_unary_and_left_chains() {
        for expression in [
            format!("{}1{}", "(".repeat(400), ")".repeat(400)),
            format!("{}1", "-".repeat(400)),
            format!("{}1", "1 + ".repeat(400)),
        ] {
            assert_eq!(
                parse(&src(&format!(
                    "def main() ret Int =\n  return {expression}"
                )))
                .unwrap_err()[0]
                    .code,
                "E_LIMIT"
            );
        }
    }
    #[test]
    fn malformed_dedent() {
        assert!(
            lex(&src(
                "def a() ret Int =\n    return 1\n  def b() ret Int =\n    return 2"
            ))
            .is_err()
        );
    }
    #[test]
    fn arbitrary_ascii_is_bounded() {
        let mut state = 0x4567_u64;
        for _ in 0..4000 {
            let mut s = String::new();
            for _ in 0..64 {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                s.push(((state >> 32) as u8 % 128) as char);
            }
            let _ = parse(&src(&s));
        }
    }
}

#[cfg(test)]
mod grammar_regressions {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    fn source(s: &str) -> std::sync::Arc<SourceSnapshot> {
        SourceStore::default()
            .add("grammar", s.as_bytes(), SourceLimit::default())
            .unwrap()
    }
    #[test]
    fn bare_cr_uses_original_positions() {
        let s = source("def main() ret Int =\r  return 42\r");
        let parsed = parse(&s).unwrap();
        assert_eq!(parsed.functions.len(), 1);
        assert_eq!(s.position(s.text().find("42").unwrap()).unwrap().line, 2);
        let rebuilt: String = parsed
            .tokens
            .iter()
            .filter(|t| !t.span.range().is_empty())
            .map(|t| s.slice(t.span).unwrap())
            .collect();
        assert_eq!(rebuilt, s.text());
    }
    #[test]
    fn conditional_operand_requires_parentheses() {
        for expression in [
            "1 + when true then 2 otherwise 3",
            "-when true then 2 otherwise 3",
            "when when true then false otherwise true then 2 otherwise 3",
        ] {
            let s = source(&format!("def main() ret Int =\n  return {expression}\n"));
            assert_eq!(parse(&s).unwrap_err()[0].code, "E_PARSE");
        }
        for expression in [
            "1 + (when true then 2 otherwise 3)",
            "-(when true then 2 otherwise 3)",
            "when (when true then false otherwise true) then 2 otherwise 3",
        ] {
            assert!(
                parse(&source(&format!(
                    "def main() ret Int =\n  return {expression}\n"
                )))
                .is_ok()
            );
        }
    }
    #[test]
    fn uppercase_call_label_is_syntax_error() {
        let s = source("def main() ret Int =\n  return call identity(Value: 42)\n");
        assert_eq!(parse(&s).unwrap_err()[0].code, "E_PARSE");
    }
}

#[cfg(test)]
mod prefix_regressions {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    #[test]
    fn logical_prefix_respects_expression_class() {
        for expression in [
            "-not true",
            "+not false",
            "-not 1 is 2",
            "not when true then true otherwise false",
            "1 + not true",
        ] {
            let s = SourceStore::default()
                .add(
                    "prefix",
                    format!("def main() ret Bool =\n  return {expression}\n").as_bytes(),
                    SourceLimit::default(),
                )
                .unwrap();
            assert_eq!(parse(&s).unwrap_err()[0].code, "E_PARSE", "{expression}");
        }
        let s = SourceStore::default()
            .add(
                "prefix",
                b"def main() ret Bool =\n  return not not (true and false)\n",
                SourceLimit::default(),
            )
            .unwrap();
        assert!(parse(&s).is_ok());
    }
}

#[cfg(test)]
mod string_and_pipeline_tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    fn source(s: &str) -> std::sync::Arc<SourceSnapshot> {
        SourceStore::default()
            .add("values", s.as_bytes(), SourceLimit::default())
            .unwrap()
    }
    #[test]
    fn unicode_string_escapes_and_lossless_tokens() {
        let s =
            source("def main() ret String =\n  return \"Olá 😀 \\u{1f680} \\n \\t \\\\ \\\" #\"\n");
        let module = parse(&s).unwrap();
        let Statement::Return(e) = &module.functions[0].statements[0] else {
            panic!("return expected")
        };
        let ExprKind::String(value) = &e.kind else {
            panic!("String expected")
        };
        assert_eq!(value, "Olá 😀 🚀 \n \t \\ \" #");
        let original: String = module
            .tokens
            .iter()
            .filter(|t| !t.span.range().is_empty())
            .map(|t| s.slice(t.span).unwrap())
            .collect();
        assert_eq!(original, s.text());
    }
    #[test]
    fn bad_escapes_are_source_errors() {
        for value in [
            r#""\q""#,
            r#""\u{}""#,
            r#""\u{d800}""#,
            r#""\u{110000}""#,
            r#""\u{0000000}""#,
            r#""\u1234""#,
            r#""\u{hi}""#,
            r#""\é""#,
            "\"broken\nline\"",
            "\"truncated",
        ] {
            assert_eq!(
                parse(&source(&format!(
                    "def main() ret String =\n  return {value}\n"
                )))
                .unwrap_err()[0]
                    .code,
                "E_PARSE",
                "{value}"
            );
        }
    }
    #[test]
    fn raw_tabs_inside_strings_are_content() {
        assert!(parse(&source("def main() ret String =\n  return \"a\tb\"\n")).is_ok());
    }
    #[test]
    fn string_byte_budget_is_explicit() {
        let s = source(&format!(
            "def main() ret String =\n  return \"{}\"\n",
            "x".repeat(MAX_STRING_BYTES + 1)
        ));
        assert_eq!(parse(&s).unwrap_err()[0].code, "E_LIMIT");
    }
    #[test]
    fn nested_pipeline_rhs_and_zero_stages() {
        assert!(parse(&source("def main() ret Int =\n  let n be take 42\n    yield it\n  return take n\n    then take it\n      yield it\n    yield it\n")).is_ok());
    }
    #[test]
    fn pipeline_needs_final_yield() {
        for text in [
            "def main() ret Int =\n  return take 1\n    then it + 1\n",
            "def main() ret Int =\n  return take 1\n    yield it\n    then it + 1\n",
        ] {
            assert_eq!(parse(&source(text)).unwrap_err()[0].code, "E_PARSE");
        }
    }
}

#[cfg(test)]
mod block_stack_regressions {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    #[test]
    fn compound_blocks_keep_expression_nodes_compact() {
        assert!(std::mem::size_of::<ExprKind>() <= 64);
    }
    #[test]
    fn nested_control_forms_respect_the_parser_budget() {
        let mut text = String::from("def main() ret Int =\n  return repeat with state be 1\n");
        for depth in 0..200 {
            text.push_str(&format!(
                "{}let child be repeat with state be 1\n",
                " ".repeat(4 + 2 * depth)
            ));
        }
        text.push_str(&format!("{}finish with 42\n", " ".repeat(404)));
        let source = SourceStore::default()
            .add("nested.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let result = parse(&source);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .iter()
                .any(|d| matches!(d.code, "E_LIMIT" | "E_PARSE"))
        );
    }
}

#[cfg(test)]
mod bounded_block_depth_tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    #[test]
    fn nested_repeat_parses_within_the_declared_budget() {
        let mut text = String::from("def main() ret Int =\n");
        for depth in 0..64 {
            text.push_str(&format!(
                "{}return repeat with state be 1\n",
                " ".repeat(2 + 2 * depth)
            ));
        }
        text.push_str(&format!("{}finish with 42\n", " ".repeat(130)));
        let source = SourceStore::default()
            .add("nested.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        assert!(parse(&source).is_ok());
    }
}

#[cfg(test)]
mod editor_call_recovery_tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};

    fn source(text: &str) -> std::sync::Arc<SourceSnapshot> {
        SourceStore::default()
            .add("calls.rava", text.as_bytes(), SourceLimit::default())
            .unwrap()
    }

    #[test]
    fn completed_multiline_calls_keep_their_existing_tree() {
        let source = source(
            "def main() ret Int =\n  return call add(\n    first: 1,\n    second: call add(first: 2, second: 3)\n  )\n",
        );
        let ordinary = parse(&source).unwrap();
        let editor = parse_for_editor(&source);
        assert!(editor.diagnostics.is_empty(), "{:?}", editor.diagnostics);
        assert_eq!(
            format!("{:?}", ordinary.functions),
            format!("{:?}", editor.module.functions)
        );
    }

    #[test]
    fn unfinished_nested_call_keeps_arguments_and_following_declaration() {
        let text = "# é😀\r\ndef main() ret Int =\r\n  return call outer(value: call inner(first: 42, second: \r\ndef after() ret Int =\r\n  return 7\r\n";
        let source = source(text);
        let parsed = parse_for_editor(&source);
        assert!(parse(&source).is_err());
        assert_eq!(
            parsed
                .module
                .functions
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            ["main", "after"]
        );
        let Statement::Return(outer) = &parsed.module.functions[0].statements[0] else {
            panic!("return retained")
        };
        let ExprKind::Call { arguments, .. } = &outer.kind else {
            panic!("outer call retained")
        };
        let ExprKind::Call { arguments, .. } = &arguments[0].value.kind else {
            panic!("inner call retained")
        };
        assert_eq!(arguments.len(), 2);
        assert!(matches!(arguments[0].value.kind, ExprKind::Integer(_)));
        assert!(matches!(arguments[1].value.kind, ExprKind::Missing(_)));
        let insertion = text.find("\r\ndef after").unwrap();
        assert_eq!(arguments[1].value.span.range(), insertion..insertion);
        assert!(parsed.diagnostics.iter().all(|d| {
            d.labels
                .iter()
                .filter(|label| label.primary)
                .all(|label| label.span.range() == (insertion..insertion))
        }));
        assert_eq!(parsed.diagnostics.len(), 3);
    }

    #[test]
    fn unfinished_call_preserves_all_following_declaration_families() {
        for next in [
            "closed type Day has\n  ordinal of Int\n",
            "for Day\n  supports order using function day key\n",
            "Day supports order using function day key\n",
            "noun day names Day\n",
            "members days of Calendar use calendar days\n",
            "A valid calendar must have at least 3 entries\n",
        ] {
            let text = format!(
                "def inspect() ret Int =\n  return call choose(first: 42, second: \n\n# retained comment\n{next}"
            );
            let source = source(&text);
            let parsed = parse_for_editor(&source);
            assert_eq!(
                parsed.module.functions.len(),
                1,
                "{next}: {:?}",
                parsed.diagnostics
            );
            assert!(
                matches!(
                    &parsed.module.functions[0].statements[0],
                    Statement::Return(Expr {
                        kind: ExprKind::Call { .. },
                        ..
                    })
                ),
                "{next}"
            );
            assert_eq!(
                parsed.module.records.len()
                    + parsed.module.comparisons.len()
                    + parsed.module.nouns.len()
                    + parsed.module.members.len()
                    + parsed.module.rules.len(),
                1,
                "{next}: {:?}",
                parsed.diagnostics
            );
            let insertion = text.find("second: ").unwrap() + 8;
            assert_eq!(
                parsed.diagnostics.len(),
                2,
                "{next}: {:?}",
                parsed.diagnostics
            );
            for diagnostic in &parsed.diagnostics {
                assert!(
                    diagnostic
                        .labels
                        .iter()
                        .filter(|label| label.primary)
                        .all(|label| label.span.range() == (insertion..insertion)),
                    "{next}: {diagnostic:?}"
                );
            }
            assert!(parse(&source).is_err());
        }
    }

    #[test]
    fn unfinished_call_retains_following_statements_in_its_function() {
        for next in ["  let after be 9\n  return after\n", "  return 9\n"] {
            let text = format!(
                "def inspect() ret Int =\n  let pending be call choose(first: 42, second: \n{next}"
            );
            let source = source(&text);
            let parsed = parse_for_editor(&source);
            let body = &parsed.module.functions[0].statements;
            assert!(
                matches!(body[0], Statement::Let { ref value, .. } if matches!(value.kind, ExprKind::Call { .. }))
            );
            assert!(matches!(body.last(), Some(Statement::Return(_))));
            assert_eq!(body.len(), if next.contains("let") { 3 } else { 2 });
            let insertion = text.find("second: ").unwrap() + 8;
            assert!(parsed.diagnostics.iter().all(|diagnostic| {
                diagnostic
                    .labels
                    .iter()
                    .filter(|label| label.primary)
                    .all(|label| label.span.range() == (insertion..insertion))
            }));
            assert!(parse(&source).is_err());
        }
    }

    #[test]
    fn call_gap_at_eof_has_original_empty_span() {
        for tail in ["first: ", "first: 42, "] {
            let text = format!("def main() ret Int =\n  return call choose({tail}");
            let source = source(&text);
            let parsed = parse_for_editor(&source);
            assert_eq!(parsed.module.functions.len(), 1);
            assert_eq!(parsed.module.functions[0].statements.len(), 1);
            assert!(parsed.diagnostics.iter().all(|d| {
                d.labels
                    .iter()
                    .filter(|label| label.primary)
                    .all(|label| label.span.range() == (text.len()..text.len()))
            }));
            assert!(parse(&source).is_err());
        }
    }
}
