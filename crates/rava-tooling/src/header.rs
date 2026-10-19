//! Definition headers, from `def` (or an anonymous `function(`) to the `=` that begins the body.
//! A header is read as a summary, so it breaks at 80 columns, in one fixed order that stops at
//! the first layout that fits: the whole header on one line; then each clause (`ret`, `requires`,
//! `where`) on its own line four spaces in; then one parameter per line, four spaces in, with the
//! `)` back at the header's column; then a long result type breaks before `because`, which lines
//! up under the start of the type; then a long `requires` list fills lines inside its brackets.
//! A parameter list whose last parameter ends with a comma stays one parameter per line.
use super::*;

pub(super) const HEADER_WIDTH: usize = 80;
const CONTINUATION: usize = 4;

/// The index of the `=` that ends the header starting at `start`, when there is one.
pub(super) fn header_end(tokens: &[Token], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(start + 1) {
        match &token.kind {
            Kind::Symbol('(' | '[' | '{') => depth += 1,
            Kind::Symbol(')' | ']' | '}') => depth = depth.saturating_sub(1),
            Kind::Symbol('=') if depth == 0 => return Some(index),
            Kind::Newline | Kind::Indent | Kind::Dedent | Kind::Eof => return None,
            _ => {}
        }
    }
    None
}

/// The tokens that carry meaning, without trivia.
fn meaningful(tokens: &[Token]) -> Vec<&Token> {
    tokens
        .iter()
        .filter(|token| !matches!(token.kind, Kind::Space | Kind::Comment | Kind::Newline))
        .collect()
}

/// Tokens joined on one line with the formatter's ordinary spacing.
pub(super) fn flat(source: &SourceSnapshot, tokens: &[&Token]) -> String {
    let mut output = String::new();
    let mut previous = None::<Previous>;
    let mut previous_was_unary = false;
    let mut phrase_words = Vec::<String>::new();
    for token in tokens {
        if needs_space(previous, &token.kind, previous_was_unary, &phrase_words) {
            output.push(' ');
        }
        output.push_str(raw(source, token));
        let current_symbol = symbol(&token.kind);
        previous_was_unary =
            matches!(current_symbol, Some('+' | '-')) && prefix_allows_unary(previous);
        previous = classify(&token.kind);
        if let Kind::Word(word) = &token.kind {
            phrase_words.push(word.clone());
        } else if !matches!(token.kind, Kind::Phrase(_)) && !matches!(current_symbol, Some('.')) {
            phrase_words.clear();
        }
    }
    output
}

struct Parts<'a> {
    /// `def name with any T(` or `function(`, without the `(`.
    head: Vec<&'a Token>,
    parameters: Vec<Vec<&'a Token>>,
    trailing_comma: bool,
    /// `ret …`, `requires […]`, `where …`, each without the final `=`.
    clauses: Vec<Vec<&'a Token>>,
}

fn parts<'a>(tokens: &[&'a Token]) -> Option<Parts<'a>> {
    let open = tokens
        .iter()
        .position(|token| token.kind == Kind::Symbol('('))?;
    let mut depth = 0usize;
    let mut close = None;
    let mut parameters = vec![Vec::new()];
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match &token.kind {
            Kind::Symbol('(' | '[' | '{') => {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            }
            Kind::Symbol(')' | ']' | '}') => {
                depth -= 1;
                if depth == 0 {
                    close = Some(index);
                    break;
                }
            }
            Kind::Symbol(',') if depth == 1 => {
                parameters.push(Vec::new());
                continue;
            }
            _ => {}
        }
        parameters.last_mut()?.push(*token);
    }
    let close = close?;
    let trailing_comma = parameters.len() > 1 && parameters.last().is_some_and(Vec::is_empty);
    parameters.retain(|parameter| !parameter.is_empty());
    let mut clauses: Vec<Vec<&Token>> = Vec::new();
    let mut started = Vec::<String>::new();
    let mut depth = 0usize;
    for token in &tokens[close + 1..tokens.len() - 1] {
        // Each clause word starts a clause once; a later one belongs to a function type.
        let starts = depth == 0
            && matches!(&token.kind, Kind::Word(word)
                if matches!(word.as_str(), "ret" | "requires" | "where") && !started.contains(word));
        if starts && let Kind::Word(word) = &token.kind {
            started.push(word.clone());
        }
        if starts || clauses.is_empty() {
            clauses.push(Vec::new());
        }
        match &token.kind {
            Kind::Symbol('(' | '[' | '{') => depth += 1,
            Kind::Symbol(')' | ']' | '}') => depth = depth.saturating_sub(1),
            _ => {}
        }
        clauses.last_mut()?.push(*token);
    }
    Some(Parts {
        head: tokens[..open].to_vec(),
        parameters,
        trailing_comma,
        clauses,
    })
}

/// The header from `tokens` (ending with its `=`) laid out from `start`, the column where it
/// begins, with continuation lines measured from `column`, the column of its line.
pub(super) fn layout(
    source: &SourceSnapshot,
    tokens: &[Token],
    start: usize,
    column: usize,
) -> Option<String> {
    let tokens = meaningful(tokens);
    let parts = parts(&tokens)?;
    let head = flat(source, &parts.head);
    let parameters = parts
        .parameters
        .iter()
        .map(|parameter| flat(source, parameter))
        .collect::<Vec<_>>();
    let clauses = parts
        .clauses
        .iter()
        .map(|clause| flat(source, clause))
        .collect::<Vec<_>>();
    let fits = |line: &str, at: usize| at + line.chars().count() <= HEADER_WIDTH;
    let first = format!("{head}({})", parameters.join(", "));
    let whole = std::iter::once(first.clone())
        .chain(clauses.iter().cloned())
        .collect::<Vec<_>>()
        .join(" ")
        + " =";
    if !parts.trailing_comma && fits(&whole, start) {
        return Some(whole);
    }
    let inner = column + CONTINUATION;
    let mut lines = Vec::new();
    if !parts.trailing_comma && fits(&first, start) {
        lines.push(first);
    } else {
        lines.push(format!("{head}("));
        let count = parameters.len();
        for (index, parameter) in parameters.iter().enumerate() {
            let comma = if index + 1 < count || parts.trailing_comma {
                ","
            } else {
                ""
            };
            lines.push(format!("{}{parameter}{comma}", " ".repeat(inner)));
        }
        lines.push(format!("{})", " ".repeat(column)));
    }
    let last = clauses.len().saturating_sub(1);
    for (index, (clause, tokens)) in clauses.iter().zip(&parts.clauses).enumerate() {
        let end = if index == last { " =" } else { "" };
        let line = format!("{clause}{end}");
        if fits(&line, inner) {
            lines.push(format!("{}{line}", " ".repeat(inner)));
        } else {
            lines.extend(broken_clause(source, tokens, inner, end));
        }
    }
    if clauses.is_empty() {
        let last = lines.last_mut()?;
        last.push_str(" =");
    }
    Some(lines.join("\n"))
}

/// A clause that does not fit: a result type breaks before `because`, aligned under the start of
/// the type; a `requires` list fills lines inside its brackets.
fn broken_clause(
    source: &SourceSnapshot,
    tokens: &[&Token],
    column: usize,
    end: &str,
) -> Vec<String> {
    let indent = " ".repeat(column);
    match tokens.first().map(|token| &token.kind) {
        Some(Kind::Word(word)) if word == "ret" => {
            let because = tokens.iter().enumerate().position(|(index, token)| {
                index > 0
                    && matches!(&token.kind, Kind::Word(word) if word == "because")
                    && depth_before(tokens, index) == 0
            });
            match because {
                Some(at) => {
                    let result = flat(source, &tokens[..at]);
                    let reason = flat(source, &tokens[at..]);
                    vec![
                        format!("{indent}{result}"),
                        format!("{}{reason}{end}", " ".repeat(column + "ret ".len())),
                    ]
                }
                None => vec![format!("{indent}{}{end}", flat(source, tokens))],
            }
        }
        Some(Kind::Word(word)) if word == "requires" => {
            let names = tokens
                .iter()
                .filter(|token| {
                    matches!(token.kind, Kind::Word(_))
                        && !matches!(&token.kind, Kind::Word(w) if w == "requires")
                })
                .map(|token| raw(source, token).to_owned())
                .collect::<Vec<_>>();
            let item_column = column + INDENT_WIDTH;
            let mut lines = vec![format!("{indent}requires [")];
            let mut line = String::new();
            for (index, name) in names.iter().enumerate() {
                let piece = if index + 1 < names.len() {
                    format!("{name},")
                } else {
                    name.clone()
                };
                let candidate = if line.is_empty() {
                    piece.clone()
                } else {
                    format!("{line} {piece}")
                };
                if !line.is_empty() && item_column + candidate.chars().count() > HEADER_WIDTH {
                    lines.push(format!("{}{line}", " ".repeat(item_column)));
                    line = piece;
                } else {
                    line = candidate;
                }
            }
            if !line.is_empty() {
                lines.push(format!("{}{line}", " ".repeat(item_column)));
            }
            lines.push(format!("{indent}]{end}"));
            lines
        }
        _ => vec![format!("{indent}{}{end}", flat(source, tokens))],
    }
}

fn depth_before(tokens: &[&Token], index: usize) -> usize {
    tokens[..index]
        .iter()
        .fold(0usize, |depth, token| match &token.kind {
            Kind::Symbol('(' | '[' | '{') => depth + 1,
            Kind::Symbol(')' | ']' | '}') => depth.saturating_sub(1),
            _ => depth,
        })
}
