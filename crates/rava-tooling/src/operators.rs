//! A line too long for its width breaks from the outside in, by role: an inline conditional
//! before its `then` and `otherwise`, otherwise at its lowest-precedence operators, `or` before
//! `and`, each new line starting with its operator or clause word. The
//! formatter adds the parentheses that break needs: the opening one ends the statement's line,
//! the operands follow one level deeper, and the closing one stands alone at the statement's
//! column. Parentheses the writer wrote are kept. A part still too long breaks the same way
//! inside its own parentheses, and a part with no such operator breaks its first group as the
//! general printer does: one element per line, one level deeper, the closing delimiter at the
//! part's column.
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
    let cuts = cuts(expression, false)?;
    let indent = " ".repeat(column);
    let mut lines = vec![format!("{} (", header::flat(source, prefix))];
    for operand in split(expression, &cuts) {
        lines.extend(part(source, operand, column + INDENT_WIDTH, width));
    }
    lines.push(format!("{indent})"));
    Some(lines.join("\n"))
}

/// Where an expression breaks: an inline conditional before its `then` and `otherwise` (its
/// condition keeps its own operators), otherwise before each `or`, or each `and` when there is
/// no `or`. A nested part that continues a chain with `and is …` keeps it on one line.
fn cuts(expression: &[&Token], nested: bool) -> Option<Vec<usize>> {
    let conditional = expression
        .first()
        .is_some_and(|token| matches!(&token.kind, Kind::Word(word) if word == "when"));
    match (
        conditional,
        depth_zero_words(expression, "then").first(),
        depth_zero_words(expression, "otherwise").first(),
    ) {
        (true, Some(&then), Some(&otherwise)) if then < otherwise => Some(vec![then, otherwise]),
        (true, ..) => None,
        _ => {
            if nested
                && expression.windows(2).any(|pair| {
                    matches!((&pair[0].kind, &pair[1].kind),
                        (Kind::Word(a), Kind::Word(b)) if a == "and" && b == "is")
                })
            {
                return None;
            }
            let operator = ["or", "and"]
                .into_iter()
                .find(|word| !depth_zero_words(expression, word).is_empty())?;
            let cuts: Vec<usize> = depth_zero_words(expression, operator)
                .into_iter()
                .filter(|&cut| cut > 0)
                .collect();
            (!cuts.is_empty()).then_some(cuts)
        }
    }
}

fn split<'a, 't>(tokens: &'a [&'t Token], cuts: &[usize]) -> Vec<&'a [&'t Token]> {
    let mut parts = Vec::new();
    let mut from = 0;
    for &cut in cuts {
        parts.push(&tokens[from..cut]);
        from = cut;
    }
    parts.push(&tokens[from..]);
    parts
}

/// The lines of one part of a broken line, starting at `column`.
fn part(source: &SourceSnapshot, tokens: &[&Token], column: usize, width: usize) -> Vec<String> {
    let indent = " ".repeat(column);
    let flat = header::flat(source, tokens);
    if column + flat.chars().count() <= width {
        return vec![format!("{indent}{flat}")];
    }
    // The clause or operator word that starts the part stays at its start: `then`, `otherwise`,
    // `and`, `or`, or the `when` of a condition.
    let lead = usize::from(tokens.first().is_some_and(|token| {
        matches!(&token.kind, Kind::Word(word)
            if matches!(word.as_str(), "then" | "otherwise" | "and" | "or")
                || (word == "when" && depth_zero_words(tokens, "then").is_empty()))
    }));
    let (lead, mut body) = tokens.split_at(lead);
    if body
        .first()
        .is_some_and(|token| token.kind == Kind::Symbol('('))
        && body
            .last()
            .is_some_and(|token| token.kind == Kind::Symbol(')'))
        && closes_at_end(body)
    {
        body = &body[1..body.len() - 1];
    }
    if let Some(cuts) = cuts(body, true) {
        let opening = header::flat(source, lead);
        let mut lines = vec![format!(
            "{indent}{opening}{}(",
            if lead.is_empty() { "" } else { " " }
        )];
        for operand in split(body, &cuts) {
            lines.extend(part(source, operand, column + INDENT_WIDTH, width));
        }
        lines.push(format!("{indent})"));
        return lines;
    }
    // No operator to break at: the first group breaks, one element per line.
    let Some((open, close)) = first_group(tokens) else {
        return vec![format!("{indent}{flat}")];
    };
    let mut lines = vec![format!(
        "{indent}{}",
        header::flat(source, &tokens[..=open])
    )];
    let inner = &tokens[open + 1..close];
    let mut from = 0;
    for comma in depth_zero_symbols(inner, ',') {
        lines.extend(part(
            source,
            &inner[from..=comma],
            column + INDENT_WIDTH,
            width,
        ));
        from = comma + 1;
    }
    if from < inner.len() {
        lines.extend(part(source, &inner[from..], column + INDENT_WIDTH, width));
    }
    lines.push(format!(
        "{indent}{}",
        header::flat(source, &tokens[close..])
    ));
    lines
}

/// The first delimited group at depth zero, as the indices of its opening and closing symbols.
fn first_group(tokens: &[&Token]) -> Option<(usize, usize)> {
    let open = tokens
        .iter()
        .position(|token| matches!(token.kind, Kind::Symbol('(' | '[' | '{')))?;
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token.kind {
            Kind::Symbol('(' | '[' | '{') => depth += 1,
            Kind::Symbol(')' | ']' | '}') => {
                depth -= 1;
                if depth == 0 {
                    return Some((open, index));
                }
            }
            _ => {}
        }
    }
    None
}

fn depth_zero_symbols(tokens: &[&Token], value: char) -> Vec<usize> {
    let mut depth = 0usize;
    let mut found = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            Kind::Symbol('(' | '[' | '{') => depth += 1,
            Kind::Symbol(')' | ']' | '}') => depth = depth.saturating_sub(1),
            Kind::Symbol(symbol) if symbol == value && depth == 0 => found.push(index),
            _ => {}
        }
    }
    found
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
