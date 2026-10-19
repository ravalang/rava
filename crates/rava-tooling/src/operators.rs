//! A line too long for its width breaks from the outside in, by role: an inline conditional
//! before its `then` and `otherwise`, otherwise at its lowest-precedence operators, `or` before
//! `and`, each new line starting with its operator or clause word. The
//! formatter adds the parentheses that break needs: the opening one ends the statement's line,
//! the operands follow one level deeper, and the closing one stands alone at the statement's
//! column. Parentheses the writer wrote are kept.
use super::*;

/// The logical line that starts at `start` and ends before its `Newline`.
pub(super) fn line_end(tokens: &[Token], start: usize) -> usize {
    tokens[start..]
        .iter()
        .position(|token| {
            matches!(
                token.kind,
                Kind::Newline | Kind::Indent | Kind::Dedent | Kind::Eof
            )
        })
        .map_or(tokens.len(), |offset| start + offset)
}

fn depth_zero_words(tokens: &[&Token], word: &str) -> Vec<usize> {
    let mut depth = 0usize;
    let mut found = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match &token.kind {
            Kind::Symbol('(' | '[' | '{') => depth += 1,
            Kind::Symbol(')' | ']' | '}') => depth = depth.saturating_sub(1),
            Kind::Word(w) if w == word && depth == 0 => found.push(index),
            _ => {}
        }
    }
    found
}

/// The line laid out by its lowest-precedence operator, when it has one and does not fit.
pub(super) fn layout(
    source: &SourceSnapshot,
    tokens: &[Token],
    column: usize,
    width: usize,
) -> Option<String> {
    let tokens: Vec<&Token> = tokens
        .iter()
        .filter(|token| !matches!(token.kind, Kind::Space | Kind::Newline))
        .collect();
    if tokens.iter().any(|token| token.kind == Kind::Comment) {
        return None;
    }
    let flat_line = header::flat(source, &tokens);
    if column + flat_line.chars().count() <= width {
        return None;
    }
    // Where the expression starts: after `let name be`, `return`, `yield` or `perform`.
    let start = match tokens.first().map(|token| &token.kind) {
        Some(Kind::Word(word)) if matches!(word.as_str(), "return" | "yield" | "perform") => 1,
        Some(Kind::Word(word)) if word == "let" => {
            depth_zero_words(&tokens, "be").first().copied()? + 1
        }
        _ => return None,
    };
    let (prefix, mut expression) = tokens.split_at(start);
    if expression.is_empty() {
        return None;
    }
    // A chain that continues with `and is …` keeps its own layout.
    if expression.windows(2).any(|pair| {
        matches!((&pair[0].kind, &pair[1].kind), (Kind::Word(a), Kind::Word(b)) if a == "and" && b == "is")
    }) {
        return None;
    }
    // Parentheses that already wrap the whole expression are kept, and the break goes inside.
    if expression
        .first()
        .is_some_and(|token| token.kind == Kind::Symbol('('))
        && expression
            .last()
            .is_some_and(|token| token.kind == Kind::Symbol(')'))
        && closes_at_end(expression)
    {
        expression = &expression[1..expression.len() - 1];
    }
    // An inline conditional is the outermost structure of its line: it breaks before `then`
    // and `otherwise`, and its condition keeps its own operators.
    let conditional = expression
        .first()
        .is_some_and(|token| matches!(&token.kind, Kind::Word(word) if word == "when"));
    let cuts = match (
        conditional,
        depth_zero_words(expression, "then").first(),
        depth_zero_words(expression, "otherwise").first(),
    ) {
        (true, Some(&then), Some(&otherwise)) if then < otherwise => vec![then, otherwise],
        _ => {
            let operator = ["or", "and"]
                .into_iter()
                .find(|word| !depth_zero_words(expression, word).is_empty())?;
            depth_zero_words(expression, operator)
        }
    };
    let mut operands = Vec::new();
    let mut from = 0;
    for cut in cuts {
        operands.push(&expression[from..cut]);
        from = cut;
    }
    operands.push(&expression[from..]);
    let indent = " ".repeat(column);
    let inner = " ".repeat(column + INDENT_WIDTH);
    let mut lines = vec![format!("{} (", header::flat(source, prefix))];
    for operand in operands {
        lines.push(format!("{inner}{}", header::flat(source, operand)));
    }
    lines.push(format!("{indent})"));
    Some(lines.join("\n"))
}

fn closes_at_end(tokens: &[&Token]) -> bool {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        match &token.kind {
            Kind::Symbol('(' | '[' | '{') => depth += 1,
            Kind::Symbol(')' | ']' | '}') => {
                depth -= 1;
                if depth == 0 && index + 1 != tokens.len() {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}
