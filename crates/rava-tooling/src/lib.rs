//! Shared developer tooling for Rava.
//!
//! The formatter and editor workspace share compiler facts and source snapshots.
#![forbid(unsafe_code)]

pub mod cache;
pub mod editor;
pub mod failure;
mod jsx;
pub mod metadata;
pub mod refactoring;
pub mod workspace;

#[cfg(test)]
#[path = "../test_support/configured.rs"]
mod configured_fixture;

use rava_source::{Diagnostic, SourceSnapshot};
use rava_syntax::{Kind, Token};

mod header;
mod operators;

const INDENT_WIDTH: usize = 2;
const DEFAULT_LINE_WIDTH: usize = 100;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FormatOptions {
    pub preserve_soft_breaks: bool,
    pub line_width: usize,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self::canonical()
    }
}

impl FormatOptions {
    pub fn canonical() -> Self {
        Self {
            preserve_soft_breaks: true,
            line_width: DEFAULT_LINE_WIDTH,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FormatResult {
    pub text: String,
    pub changed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Previous {
    WordLike,
    Prefix,
    Open(char),
    Close,
    Symbol(char),
    Possessive,
    Compare,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Delimiter {
    symbol: char,
    broken: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct GroupLayout {
    flat_width: usize,
    /// What follows the group on its source line.
    tail_width: usize,
    /// What follows the group up to the next comma or the enclosing closing delimiter: all
    /// that shares its line when the enclosing group is broken.
    element_tail_width: usize,
    source_has_break: bool,
    /// The last element ends with a comma, which keeps the group one element per line.
    trailing_comma: bool,
    /// A comment inside the group ends its line, so the group cannot be joined.
    has_comment: bool,
}

fn word_like(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Deferred(_)
            | Kind::Word(_)
            | Kind::Phrase(_)
            | Kind::Integer(_)
            | Kind::Number(_)
            | Kind::String(_)
    )
}

fn symbol(kind: &Kind) -> Option<char> {
    match kind {
        Kind::Symbol(value) => Some(*value),
        _ => None,
    }
}

fn raw<'a>(source: &'a SourceSnapshot, token: &Token) -> &'a str {
    source
        .slice(token.span)
        .expect("lexer token span belongs to its source")
}

fn is_operator_symbol(value: char) -> bool {
    matches!(value, '+' | '-' | '*' | '/' | '=' | '<' | '>')
}

fn prefix_word(word: &str) -> bool {
    matches!(
        word,
        "is" | "not"
            | "then"
            | "otherwise"
            | "be"
            | "return"
            | "yield"
            | "with"
            | "and"
            | "or"
            | "plus"
            | "minus"
            | "times"
            | "by"
    )
}

fn prefix_allows_unary(previous: Option<Previous>) -> bool {
    matches!(
        previous,
        None | Some(Previous::Open(_))
            | Some(Previous::Prefix)
            | Some(Previous::Symbol(','))
            | Some(Previous::Symbol(':'))
            | Some(Previous::Compare)
            | Some(Previous::Symbol('='))
            | Some(Previous::Symbol('+'))
            | Some(Previous::Symbol('-'))
            | Some(Previous::Symbol('*'))
            | Some(Previous::Symbol('/'))
    )
}

fn tight_open_paren(words: &[String]) -> bool {
    words
        .iter()
        .any(|word| matches!(word.as_str(), "def" | "call" | "function" | "Function"))
}

fn classify(kind: &Kind) -> Option<Previous> {
    if let Kind::Word(word) = kind
        && prefix_word(word)
    {
        return Some(Previous::Prefix);
    }
    if word_like(kind) {
        return Some(Previous::WordLike);
    }
    match kind {
        Kind::Possessive => Some(Previous::Possessive),
        Kind::Compare(_) => Some(Previous::Compare),
        Kind::Symbol(value @ ('(' | '[' | '{')) => Some(Previous::Open(*value)),
        Kind::Symbol(')' | ']' | '}') => Some(Previous::Close),
        Kind::Symbol(value) => Some(Previous::Symbol(*value)),
        _ => None,
    }
}

fn trim_spaces(output: &mut String) {
    while output.ends_with(' ') {
        output.pop();
    }
}

fn push_hard_newline(output: &mut String) {
    trim_spaces(output);
    if output.is_empty() || output.ends_with("\n\n") {
        return;
    }
    output.push('\n');
}

fn push_soft_newline(output: &mut String) {
    trim_spaces(output);
    if !output.ends_with('\n') {
        output.push('\n');
    }
}

fn current_column(output: &str) -> usize {
    output
        .rsplit_once('\n')
        .map_or(output, |(_, tail)| tail)
        .chars()
        .count()
}

fn mark_delimiters_broken(delimiters: &mut [Delimiter]) {
    for delimiter in delimiters {
        delimiter.broken = true;
    }
}

fn flattened_width(text: &str) -> usize {
    let mut width = 0usize;
    let mut in_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !in_space {
                width = width.saturating_add(1);
            }
            in_space = true;
        } else {
            width = width.saturating_add(1);
            in_space = false;
        }
    }
    width
}

/// The multiline body of a `jsx` literal whose delimiters sit at `outer`
/// indentation levels; its body lines sit one level deeper.
fn jsx_layout(kind: &Kind, outer: usize, line_width: usize) -> Option<String> {
    let Kind::Deferred(literal) = kind else {
        return None;
    };
    if literal.kind != "jsx" {
        return None;
    }
    jsx::multiline_body(
        &literal.value,
        line_width,
        INDENT_WIDTH.saturating_mul(outer.saturating_add(1)),
    )
}

fn delimiter_groups(
    source: &SourceSnapshot,
    tokens: &[Token],
    line_width: usize,
) -> Vec<Option<GroupLayout>> {
    let mut groups = vec![None; tokens.len()];
    let mut multiline_prefix = vec![0usize; tokens.len() + 1];
    let mut structural_indent = 0usize;
    let mut open_groups = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        match &token.kind {
            Kind::Indent => structural_indent = structural_indent.saturating_add(1),
            Kind::Dedent => structural_indent = structural_indent.saturating_sub(1),
            Kind::Symbol('(' | '[' | '{') => open_groups = open_groups.saturating_add(1),
            Kind::Symbol(')' | ']' | '}') => open_groups = open_groups.saturating_sub(1),
            _ => {}
        }
        let outer = structural_indent.saturating_add(open_groups);
        let multiline = jsx_layout(&token.kind, outer, line_width).is_some();
        multiline_prefix[index + 1] = multiline_prefix[index] + usize::from(multiline);
    }

    let mut stack = Vec::<(usize, char)>::new();
    for (index, token) in tokens.iter().enumerate() {
        let Some(value) = symbol(&token.kind) else {
            continue;
        };
        match value {
            '(' | '[' | '{' => stack.push((index, value)),
            ')' | ']' | '}' => {
                let Some((open_index, open)) = stack.pop() else {
                    continue;
                };
                if !matches!((open, value), ('(', ')') | ('[', ']') | ('{', '}')) {
                    continue;
                }
                let start = tokens[open_index].span.range().start;
                let end = token.span.range().end;
                let text = source.text().get(start..end).unwrap_or("");
                let line_end = source.text()[end..]
                    .find(['\n', '\r'])
                    .map_or(source.text().len(), |position| end + position);
                let tail = source.text().get(end..line_end).unwrap_or("");
                let mut depth = 0usize;
                let mut element_end = line_end;
                for token in &tokens[index + 1..] {
                    match token.kind {
                        Kind::Symbol('(' | '[' | '{') => depth += 1,
                        Kind::Symbol(')' | ']' | '}') if depth == 0 => {
                            element_end = token.span.range().start;
                            break;
                        }
                        Kind::Symbol(')' | ']' | '}') => depth -= 1,
                        Kind::Symbol(',') if depth == 0 => {
                            element_end = token.span.range().end;
                            break;
                        }
                        Kind::Newline | Kind::Indent | Kind::Dedent | Kind::Eof => {
                            element_end = token.span.range().start.max(end);
                            break;
                        }
                        _ => {}
                    }
                }
                let element_tail = source.text().get(end..element_end).unwrap_or("");
                let inner = &tokens[open_index + 1..index];
                let last = inner
                    .iter()
                    .rev()
                    .find(|token| !matches!(token.kind, Kind::Space | Kind::Newline));
                groups[open_index] = Some(GroupLayout {
                    flat_width: if open == '{' || inner.iter().any(|t| t.kind == Kind::Symbol('{'))
                    {
                        // Include canonical inner brace spaces in enclosing groups too,
                        // before any width decision. Otherwise a nested group can change
                        // its layout again on a later formatting pass.
                        let meaningful = tokens[open_index..=index]
                            .iter()
                            .filter(|t| !matches!(t.kind, Kind::Space | Kind::Newline))
                            .collect::<Vec<_>>();
                        header::flat(source, &meaningful).chars().count()
                    } else {
                        flattened_width(text)
                    },
                    tail_width: flattened_width(tail),
                    element_tail_width: flattened_width(element_tail.trim_end()),
                    source_has_break: multiline_prefix[index]
                        .saturating_sub(multiline_prefix[open_index])
                        > 0,
                    trailing_comma: last.is_some_and(|token| token.kind == Kind::Symbol(',')),
                    has_comment: inner.iter().any(|token| token.kind == Kind::Comment),
                });
            }
            _ => {}
        }
    }
    groups
}

fn needs_space(
    previous: Option<Previous>,
    current: &Kind,
    previous_was_unary: bool,
    phrase_words: &[String],
) -> bool {
    let Some(previous) = previous else {
        return false;
    };

    if matches!(current, Kind::Possessive) {
        return false;
    }

    if previous == Previous::Open('{') {
        return !matches!(current, Kind::Symbol('}'));
    }
    if matches!(current, Kind::Symbol('}')) {
        return true;
    }

    // A Text literal is one surface literal even though the lossless lexer
    // exposes the text introducer and quoted payload as separate tokens.
    if matches!(current, Kind::String(_)) && phrase_words.last().is_some_and(|word| word == "text")
    {
        return false;
    }

    if let Some(current_symbol) = symbol(current) {
        if matches!(
            current_symbol,
            ')' | ']' | '}' | ',' | '.' | '?' | ':' | '%'
        ) {
            return false;
        }
        if matches!(current_symbol, '(' | '[' | '{') {
            if current_symbol == '(' && tight_open_paren(phrase_words) {
                return false;
            }
            return !matches!(previous, Previous::Open(_) | Previous::Symbol('.'));
        }
        if is_operator_symbol(current_symbol) {
            return !(matches!(current_symbol, '+' | '-') && matches!(previous, Previous::Open(_)));
        }
    }

    if matches!(current, Kind::Compare(_)) {
        return true;
    }

    match previous {
        Previous::Open(_) | Previous::Symbol('.') => false,
        Previous::Symbol(',') | Previous::Symbol(':') | Previous::Compare => true,
        Previous::Symbol('%') => true,
        // `(step)? because Case` and `(step)? otherwise value`: a word follows the mark.
        Previous::Symbol('?') => {
            matches!(current, Kind::Word(word) if word == "because" || word == "otherwise")
        }
        Previous::Symbol(value) if is_operator_symbol(value) => !previous_was_unary,
        Previous::WordLike | Previous::Prefix | Previous::Possessive | Previous::Close => true,
        Previous::Symbol(_) => false,
    }
}

fn format_once(
    source: &SourceSnapshot,
    options: FormatOptions,
) -> Result<FormatResult, Vec<Diagnostic>> {
    let parsed = rava_syntax::parse_for_formatting(source);
    if !parsed.diagnostics.is_empty() {
        return Err(parsed.diagnostics);
    }
    let joined_fields: std::collections::BTreeSet<_> = parsed
        .module
        .records
        .iter()
        .flat_map(|record| record.fields.iter().skip(1))
        .map(|field| field.private_span.unwrap_or(field.span).range().start)
        .collect();
    drop(parsed);

    let tokens = rava_syntax::lex(source).map_err(|diagnostic| vec![diagnostic])?;
    let groups = delimiter_groups(source, &tokens, options.line_width);
    let mut output = String::with_capacity(source.text().len().saturating_add(1));
    let mut structural_indent = 0usize;
    let mut delimiters = Vec::<Delimiter>::new();
    let mut previous = None::<Previous>;
    let mut previous_was_unary = false;
    let mut line_start = true;
    let mut pending_space = false;
    let mut phrase_words = Vec::<String>::new();
    let mut skip_until = 0usize;

    for (token_index, token) in tokens.iter().enumerate() {
        if token_index < skip_until {
            continue;
        }
        if delimiters.is_empty()
            && matches!(&token.kind, Kind::Word(word) if word == "def")
            && let Some(end) = header::header_end(&tokens, token_index)
        {
            let column = INDENT_WIDTH * structural_indent;
            if line_start {
                output.push_str(&" ".repeat(column));
            } else if !output.ends_with(' ') {
                output.push(' ');
            }
            let start = current_column(&output);
            if let Some(text) = header::layout(source, &tokens[token_index..=end], start, column) {
                output.push_str(&text);
                skip_until = end + 1;
                line_start = false;
                pending_space = false;
                previous = Some(Previous::Symbol('='));
                previous_was_unary = false;
                phrase_words.clear();
                continue;
            }
            if line_start {
                trim_spaces(&mut output);
            }
        }
        if line_start
            && delimiters.is_empty()
            && matches!(&token.kind, Kind::Word(word)
                if matches!(word.as_str(), "let" | "return" | "yield" | "perform"))
        {
            let end = operators::line_end(&tokens, token_index);
            let column = INDENT_WIDTH * structural_indent;
            if let Some(text) = operators::layout(
                source,
                &tokens[token_index..end],
                column,
                options.line_width,
            ) {
                output.push_str(&" ".repeat(column));
                output.push_str(&text);
                skip_until = end;
                line_start = false;
                pending_space = false;
                previous = Some(Previous::Close);
                previous_was_unary = false;
                phrase_words.clear();
                continue;
            }
        }
        match &token.kind {
            Kind::Indent => {
                structural_indent = structural_indent.saturating_add(1);
                continue;
            }
            Kind::Dedent => {
                structural_indent = structural_indent.saturating_sub(1);
                continue;
            }
            Kind::Space => {
                let whitespace = raw(source, token);
                // A line break inside a group survives only where the group is broken and the
                // break follows a comment; elsewhere the group's layout decides.
                let after_comment = output
                    .rsplit_once('\n')
                    .map_or(output.as_str(), |(_, line)| line)
                    .contains('#');
                if options.preserve_soft_breaks
                    && after_comment
                    && (whitespace.contains('\n') || whitespace.contains('\r'))
                {
                    push_soft_newline(&mut output);
                    mark_delimiters_broken(&mut delimiters);
                    line_start = true;
                    pending_space = false;
                    previous = None;
                    previous_was_unary = false;
                    phrase_words.clear();
                } else if !line_start {
                    pending_space = true;
                }
                continue;
            }
            Kind::Newline => {
                if raw(source, token).is_empty() {
                    continue;
                }
                push_hard_newline(&mut output);
                line_start = true;
                pending_space = false;
                previous = None;
                previous_was_unary = false;
                phrase_words.clear();
                continue;
            }
            Kind::Comment => {
                if line_start {
                    let continuation = delimiters.len();
                    // The lexer emits a dedent at the next code token, after any
                    // intervening comment lines. Keep a comment at its source
                    // indentation when that is shallower than the pending block.
                    let before = &source.text()[..token.span.range().start];
                    let source_indent = before.rsplit(['\n', '\r']).next().unwrap().len();
                    let canonical_indent =
                        INDENT_WIDTH * structural_indent.saturating_add(continuation);
                    output.push_str(&" ".repeat(canonical_indent.min(source_indent)));
                } else if !output.ends_with(' ') {
                    output.push(' ');
                }
                output.push_str(raw(source, token));
                line_start = false;
                pending_space = false;
                previous = Some(Previous::WordLike);
                previous_was_unary = false;
                phrase_words.clear();
                continue;
            }
            Kind::Eof => break,
            _ => {}
        }

        let current_symbol = symbol(&token.kind);
        let closing = current_symbol.filter(|value| matches!(value, ')' | ']' | '}'));

        let closing_broken =
            closing.is_some() && delimiters.last().is_some_and(|delimiter| delimiter.broken);
        if closing_broken && !line_start {
            push_soft_newline(&mut output);
            line_start = true;
            pending_space = false;
            previous = None;
            previous_was_unary = false;
            phrase_words.clear();
        }

        let break_inside_group = !line_start
            && delimiters.last().is_some_and(|delimiter| delimiter.broken)
            && matches!(
                previous,
                Some(Previous::Open(_)) | Some(Previous::Symbol(','))
            );
        if break_inside_group {
            push_soft_newline(&mut output);
            line_start = true;
            pending_space = false;
            previous = None;
            previous_was_unary = false;
            phrase_words.clear();
        }

        if line_start {
            let broken_depth = delimiters
                .iter()
                .filter(|delimiter| delimiter.broken)
                .count();
            let continuation = broken_depth.saturating_sub(usize::from(closing_broken));
            output.push_str(
                &" ".repeat(INDENT_WIDTH * structural_indent.saturating_add(continuation)),
            );
            if joined_fields.contains(&token.span.range().start) {
                output.push_str("and ");
            }
            line_start = false;
        } else {
            let spacing = needs_space(previous, &token.kind, previous_was_unary, &phrase_words);
            if spacing && (pending_space || !output.ends_with(' ')) && !output.ends_with(' ') {
                output.push(' ');
            }
        }

        let outer = structural_indent.saturating_add(delimiters.len());
        if let Some(body) = jsx_layout(&token.kind, outer, options.line_width) {
            output.push_str("jsx\"\"\"");
            output.push('\n');
            mark_delimiters_broken(&mut delimiters);
            for line in body.lines() {
                output.push_str(&" ".repeat(INDENT_WIDTH * (outer + 1)));
                output.push_str(line);
                output.push('\n');
            }
            output.push_str(&" ".repeat(INDENT_WIDTH * outer));
            output.push_str("\"\"\"");
        } else {
            output.push_str(raw(source, token));
        }

        let is_unary = matches!(current_symbol, Some('+' | '-')) && prefix_allows_unary(previous);
        previous_was_unary = is_unary;
        previous = if matches!(&token.kind, Kind::Word(word) if word == "to")
            && (matches!(phrase_words.as_slice(), [.., is, equal] if is == "is" && equal == "equal")
                || matches!(phrase_words.as_slice(), [.., is, not, equal]
                    if is == "is" && not == "not" && equal == "equal"))
        {
            Some(Previous::Prefix)
        } else {
            classify(&token.kind)
        };
        pending_space = false;

        if let Kind::Word(word) = &token.kind {
            phrase_words.push(word.clone());
        } else if !matches!(token.kind, Kind::Phrase(_)) && !matches!(current_symbol, Some('.')) {
            phrase_words.clear();
        }

        if let Some(value) = current_symbol {
            match value {
                '(' | '[' | '{' => {
                    let layout = groups[token_index];
                    let start_column = current_column(&output).saturating_sub(1);
                    // One layout for each group: it is joined when it fits, unless its last
                    // element ends with a comma or it holds a comment.
                    // The parentheses of a type break last: only when the type alone does
                    // not fit, so the groups after it break first.
                    let type_group = value == '('
                        && tokens[..token_index]
                            .iter()
                            .rev()
                            .find(|token| !matches!(token.kind, Kind::Space | Kind::Comment))
                            .is_some_and(
                                |token| matches!(&token.kind, Kind::Word(word) if word == "of"),
                            );
                    let broken = layout.is_some_and(|layout| {
                        layout.source_has_break
                            || layout.trailing_comma
                            || layout.has_comment
                            || start_column
                                .saturating_add(layout.flat_width)
                                .saturating_add(if type_group {
                                    0
                                } else if delimiters.last().is_some_and(|d| d.broken) {
                                    layout.element_tail_width
                                } else {
                                    layout.tail_width
                                })
                                > options.line_width
                    });
                    delimiters.push(Delimiter {
                        symbol: value,
                        broken,
                    });
                }
                ')' if delimiters.last().is_some_and(|d| d.symbol == '(') => {
                    delimiters.pop();
                }
                ']' if delimiters.last().is_some_and(|d| d.symbol == '[') => {
                    delimiters.pop();
                }
                '}' if delimiters.last().is_some_and(|d| d.symbol == '{') => {
                    delimiters.pop();
                }
                ',' | ':' => pending_space = true,
                _ => {}
            }
        }
    }

    trim_spaces(&mut output);
    while output.ends_with('\n') {
        output.pop();
    }
    output.push('\n');
    let output = sorted_imports(&output);

    Ok(FormatResult {
        changed: output != source.text(),
        text: output,
    })
}

/// The import block in module-path order, `Rava.` modules first, each comment kept with the
/// import below it. Only a block of import lines and their comments moves.
fn sorted_imports(text: &str) -> String {
    let lines = text.split_inclusive('\n').collect::<Vec<_>>();
    let Some(first) = lines.iter().position(|line| line.starts_with("import ")) else {
        return text.to_owned();
    };
    let mut start = first;
    while start > 0 && lines[start - 1].starts_with('#') {
        start -= 1;
    }
    let mut end = first;
    let mut groups: Vec<(String, Vec<&str>)> = Vec::new();
    let mut pending = lines[start..first].to_vec();
    while end < lines.len() {
        let line = lines[end];
        if let Some(rest) = line.strip_prefix("import ") {
            let path = rest.split_whitespace().next().unwrap_or("").to_owned();
            pending.push(line);
            groups.push((path, std::mem::take(&mut pending)));
        } else if line.starts_with('#') {
            pending.push(line);
        } else {
            break;
        }
        end += 1;
    }
    let end = end - pending.len();
    groups.sort_by(|(a, _), (b, _)| {
        (!a.starts_with("Rava."), a.as_str()).cmp(&(!b.starts_with("Rava."), b.as_str()))
    });
    let mut out = lines[..start].concat();
    for (_, group) in groups {
        out.push_str(&group.concat());
    }
    out.push_str(&lines[end..].concat());
    out
}

/// Canonical layout closes width-driven breaks before publication.
pub fn format(
    source: &SourceSnapshot,
    options: FormatOptions,
) -> Result<FormatResult, Vec<Diagnostic>> {
    let first = format_once(source, options)?;
    if !first.changed {
        rava_syntax::parse(source)?;
        return Ok(first);
    }
    let formatted = rava_source::SourceStore::default()
        .add(
            source.name(),
            first.text.as_bytes(),
            rava_source::SourceLimit::default(),
        )
        .map_err(|error| {
            vec![failure::format_output(
                source,
                &[error.diagnostic(source.name())],
            )]
        })?;
    let second = format_once(&formatted, options)
        .map_err(|errors| vec![failure::format_output(source, &errors)])?;
    let final_source = if second.changed {
        rava_source::SourceStore::default()
            .add(
                source.name(),
                second.text.as_bytes(),
                rava_source::SourceLimit::default(),
            )
            .map_err(|error| {
                vec![failure::format_output(
                    source,
                    &[error.diagnostic(source.name())],
                )]
            })?
    } else {
        formatted
    };
    rava_syntax::parse(&final_source)
        .map_err(|errors| vec![failure::format_output(source, &errors)])?;
    Ok(FormatResult {
        changed: second.text != source.text(),
        text: second.text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    use rava_syntax::Kind;
    use std::path::{Path, PathBuf};

    fn source(name: &str, text: &str) -> std::sync::Arc<SourceSnapshot> {
        let mut store = SourceStore::default();
        store
            .add(name, text.as_bytes(), SourceLimit::default())
            .unwrap()
    }

    fn formatted(text: &str) -> String {
        let source = source("test.rava", text);
        format(&source, FormatOptions::canonical()).unwrap().text
    }

    fn jsx_shape(nodes: &[rava_format::markup::html::Node]) -> String {
        use rava_format::markup::html::{AttributeValue, Node};
        fn walk(nodes: &[Node], out: &mut String) {
            for node in nodes {
                match node {
                    Node::Text(text) => {
                        out.push_str("T(");
                        out.push_str(text);
                        out.push(')');
                    }
                    Node::Hole(hole) => {
                        out.push_str("H(");
                        out.push_str(&hole.name);
                        out.push(')');
                    }
                    Node::Element {
                        name,
                        attributes,
                        children,
                        ..
                    } => {
                        out.push_str("E(");
                        out.push_str(name);
                        for attribute in attributes {
                            out.push('|');
                            out.push_str(&attribute.name);
                            out.push('=');
                            match &attribute.value {
                                AttributeValue::Text(value) => {
                                    out.push_str("T:");
                                    out.push_str(value);
                                }
                                AttributeValue::Url(value) => {
                                    out.push_str("U:");
                                    out.push_str(&value.text);
                                }
                                AttributeValue::Hole(hole) => {
                                    out.push_str("H:");
                                    out.push_str(&hole.name);
                                }
                            }
                        }
                        out.push('[');
                        walk(children, out);
                        out.push_str("])");
                    }
                }
            }
        }
        let mut out = String::new();
        walk(nodes, &mut out);
        out
    }

    /// Whether `formatted` is `original` with balanced parentheses added and nothing else
    /// changed: the formatter adds the parentheses an operator break needs.
    fn with_added_parentheses(original: &[String], formatted: &[String]) -> bool {
        let mut next = original.iter().peekable();
        let mut open = 0usize;
        for token in formatted {
            if next.peek() == Some(&token) {
                next.next();
                continue;
            }
            match token.as_str() {
                "(" => open += 1,
                ")" if open > 0 => open -= 1,
                _ => return false,
            }
        }
        next.peek().is_none() && open == 0
    }

    fn lexical_payloads(text: &str) -> Vec<String> {
        let source = source("payloads.rava", text);
        rava_syntax::lex(&source)
            .unwrap()
            .into_iter()
            .filter(|token| {
                !matches!(
                    token.kind,
                    Kind::Space | Kind::Newline | Kind::Indent | Kind::Dedent | Kind::Eof
                )
            })
            .map(|token| match &token.kind {
                Kind::Deferred(literal) if literal.kind == "jsx" => {
                    let nodes =
                        rava_format::markup::html::parse(&literal.value, true, true, None).unwrap();
                    format!("jsx:{}", jsx_shape(&nodes))
                }
                _ => source.slice(token.span).unwrap().to_string(),
            })
            .collect()
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Gap {
        Tight,
        Space,
        Break,
    }

    fn spacing_profile(text: &str) -> Vec<(String, Gap)> {
        let source = source("spacing.rava", text);
        let tokens = rava_syntax::lex(&source)
            .unwrap()
            .into_iter()
            .filter(|token| {
                !matches!(
                    token.kind,
                    Kind::Space | Kind::Newline | Kind::Indent | Kind::Dedent | Kind::Eof
                )
            })
            .collect::<Vec<_>>();
        tokens
            .iter()
            .enumerate()
            .map(|(index, token)| {
                let payload = match &token.kind {
                    Kind::Deferred(literal) => format!("{}\"\"\"", literal.kind),
                    _ => source.slice(token.span).unwrap().to_string(),
                };
                let gap = tokens.get(index + 1).map_or(Gap::Break, |next| {
                    let between = &source.text()[token.span.range().end..next.span.range().start];
                    if between.is_empty() {
                        Gap::Tight
                    } else if between.contains(['\n', '\r']) {
                        Gap::Break
                    } else {
                        Gap::Space
                    }
                });
                (payload, gap)
            })
            .collect()
    }

    #[test]
    fn canonical_spacing_and_indentation() {
        let input =
            "def main( value of Int ) ret Int =\r\n    let x be value+1   \r\n    return x\r\n";
        assert_eq!(
            formatted(input),
            "def main(value of Int) ret Int =\n  let x be value + 1\n  return x\n"
        );
    }

    #[test]
    fn braces_are_spaced_and_other_delimiters_remain_tight() {
        let input = "def main() ret Int =\n  let record be Box {value:[-1,2]}\n  let nested be Box {value:Box {value:(-1)}}\n  let items be a dictionary of Int to String with {-1:\"minus\"}\n  let empty be a dictionary of Int to String with { }\n  return 0\n";
        let expected = "def main() ret Int =\n  let record be Box { value: [-1, 2] }\n  let nested be Box { value: Box { value: (-1) } }\n  let items be a dictionary of Int to String with { -1: \"minus\" }\n  let empty be a dictionary of Int to String with {}\n  return 0\n";
        assert_eq!(formatted(input), expected);
        assert_eq!(formatted(expected), expected);
    }

    #[test]
    fn default_arguments_and_literal_strings_keep_their_content() {
        let expected = "def greeting(for name of String, ending of String default literal\"$${suffix}\")\n    ret String =\n  let template be literal\"\"\"\n    Olá ${name}\n    $$\n    \"\"\"\n  return template\n";
        assert_eq!(formatted(expected), expected);
        assert_eq!(formatted(&formatted(expected)), expected);
    }

    #[test]
    fn formatter_migrates_record_joins_without_rewriting_literal_contents() {
        let input = "# ação 🙂\r\ntype Contact has\r\n  name of String\r\n  # owner note\r\n  private note of String\r\nclosed type Token has\r\n  value of Int\r\n  version of Int\r\n  supports equality using function key\r\ndef example() ret String =\r\n  return literal\"type Fake has\\n  one of Int\\n  two of Int\\n\"\r\n";
        let expected = "# ação 🙂\ntype Contact has\n  name of String\n  # owner note\n  and private note of String\nclosed type Token has\n  value of Int\n  and version of Int\n  supports equality using function key\ndef example() ret String =\n  return literal\"type Fake has\\n  one of Int\\n  two of Int\\n\"\n";
        assert_eq!(formatted(input), expected);
        assert_eq!(formatted(expected), expected);
        assert!(rava_syntax::parse(&source("fixed.rava", expected)).is_ok());
    }

    #[test]
    fn possessive_projection_keeps_its_following_space() {
        let canonical = "def total(for group of Group of (String, Sale)) ret Int =
  let total be from group's items as sale
    then calculate sum of sale's amount
  return total
";
        assert_eq!(formatted(canonical), canonical);
        let output = formatted(
            "def total(for group of Group of (String, Sale)) ret Int =
  let total be from group's   items as sale
    then calculate sum of sale 's amount
  return total
",
        );
        assert_eq!(output, canonical);
        assert!(!output.contains("'samount"));
        assert!(!output.contains(" 's"));
    }

    #[test]
    fn type_applications_keep_a_space_before_their_arguments() {
        let canonical = "def large(item of Int) ret Bool =
  return item >= 10

def search with any Item(in items of List of Item) ret Option of Item =
  let predicate as Function(item of Int) ret (Bool) requires [] be function large
  return absent

def sum leaves(in tree of Tree of (Int))
    ret List of (Pair of Int and (Option of Int)) =
  let pairs as List of (Pair of Int and Int) be []
  return call sum leaves(in: tree)

def amount of(sale of Sale) ret Int =
  return call amount of(sale: sale) + call M.value()
";
        assert_eq!(formatted(canonical), canonical);
        let output = formatted(
            "def large(item of Int) ret Bool =
  return item >= 10

def search with any Item (in items of List of Item) ret Option of Item =
  let predicate as Function (item of Int) ret(Bool) requires [] be function large
  return absent

def sum leaves (in tree of Tree of(Int)) ret List of(Pair of Int and(Option of Int)) =
  let pairs as List of(Pair of Int and Int) be []
  return call sum leaves (in: tree)

def amount of (sale of Sale) ret Int =
  return call amount of (sale: sale) + call M.value ()
",
        );
        assert_eq!(output, canonical);
        assert!(!output.contains("of(Int)"));
        assert!(!output.contains("leaves ("));
    }

    #[test]
    fn unary_signs_stay_tight_while_binary_operators_stay_spaced() {
        let canonical = "def main(value of Int) ret Int =
  let a be value - 1
  let b be -1
  let c be [-1, 0, +42]
  let d be (-1) * (value + -1)
  let e be Leaf with -38
  let f be call add(first: -1, second: -2)
  let g be when value is -1 then -2 otherwise not -3
  let h be value minus -1 plus -2
  when value
    is -1 then
      yield -1
    is anything then
      yield value - -1
  return -1
";
        assert_eq!(formatted(canonical), canonical);
        let output = formatted(
            "def main(value of Int) ret Int =
  let a be value-1
  let b be - 1
  let c be [ - 1, 0, + 42 ]
  let d be ( - 1 )*( value+ -1 )
  let e be Leaf with - 38
  let f be call add(first:- 1, second: - 2)
  let g be when value is - 1 then - 2 otherwise not - 3
  let h be value minus - 1 plus - 2
  when value
    is - 1 then
      yield - 1
    is anything then
      yield value - - 1
  return - 1
",
        );
        assert_eq!(output, canonical);
        assert!(!output.contains("is - 1"));
        assert!(!output.contains("[ -"));
        assert!(!output.contains("( -"));
    }

    #[test]
    fn spec_examples_keep_every_space_between_tokens_that_share_a_line() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/spec/v0.1/examples");
        let mut paths = Vec::new();
        visit_rava(&root, &mut paths);
        paths.sort();
        assert_eq!(
            paths.len(),
            20,
            "update the specification example set deliberately"
        );

        for path in paths {
            let text = std::fs::read_to_string(&path).unwrap();
            let before = spacing_profile(&text);
            // The parentheses the formatter adds for an operator break are not the writer's
            // tokens; they are set aside before the spacing is compared.
            let mut after = Vec::with_capacity(before.len());
            for entry in spacing_profile(&formatted(&text)) {
                if before
                    .get(after.len())
                    .is_some_and(|(token, _)| *token == entry.0)
                {
                    after.push(entry);
                } else {
                    assert!(
                        matches!(entry.0.as_str(), "(" | ")"),
                        "token sequence changed: {path:?}"
                    );
                }
            }
            assert_eq!(
                before.len(),
                after.len(),
                "token sequence changed: {path:?}"
            );
            for (index, ((token, source_gap), (output_token, output_gap))) in
                before.iter().zip(&after).enumerate()
            {
                assert_eq!(token, output_token, "token changed: {path:?}");
                if *source_gap == Gap::Break || *output_gap == Gap::Break {
                    continue;
                }
                let next = before[index + 1].0.as_str();
                let inside_delimiter =
                    matches!(token.as_str(), "(" | "[" | "{") || matches!(next, ")" | "]" | "}");
                if inside_delimiter {
                    let spaced_brace =
                        (token == "{" && next != "}") || (next == "}" && token != "{");
                    assert_eq!(
                        *output_gap,
                        if spaced_brace { Gap::Space } else { Gap::Tight },
                        "{path:?}: space inside a grouping delimiter after {token:?}"
                    );
                    continue;
                }
                assert_eq!(
                    source_gap, output_gap,
                    "{path:?}: spacing changed between {token:?} and {next:?}"
                );
            }
        }
    }

    #[test]
    fn comments_and_lexical_payloads_are_preserved() {
        let input = "# top\r\ndef main( ) ret String = # inline\r\n    return \"a  b\" # tail\r\n";
        let output = formatted(input);
        assert_eq!(lexical_payloads(input), lexical_payloads(&output));
        assert!(output.contains("# top"));
        assert!(output.contains("# inline"));
        assert!(output.contains("# tail"));
        assert!(output.contains("\"a  b\""));
    }

    #[test]
    fn top_level_documentation_after_an_indented_type_stays_top_level() {
        let input = "domain Example\npublic type Choice is either\n  First\n  or Second\n\n## @rava 1\n## Describes the entry.\npublic def main() ret Int =\n  return 1\n";
        let output = formatted(input);
        assert_eq!(output, input);
        assert_eq!(formatted(&output), output);
    }

    #[test]
    fn native_literal_body_is_opaque() {
        let input = concat!(
            "def main() ret Html =\n  let name be \"Rava\"\n  return html\"\"\"<p>  $",
            "{name}</p>\r\n  next\"\"\"\n"
        );
        let output = formatted(input);
        assert!(output.contains(concat!("html\"\"\"<p>  $", "{name}</p>\r\n  next\"\"\"")));
        assert_eq!(lexical_payloads(input), lexical_payloads(&output));
    }

    #[test]
    fn nested_jsx_is_formatted_as_structure() {
        let input = concat!(
            "def main() ret Ui =\n",
            "  let top be call ui text(from: \"top\")\n",
            "  let body be call ui text(from: \"body\")\n",
            "  return jsx\"\"\"<article><Report title=\"Review\">${top}${body}</Report></article>\"\"\"\n",
        );
        let output = formatted(input);
        assert!(output.contains(
            "  return jsx\"\"\"\n    <article>\n      <Report title=\"Review\">\n        ${top}\n        ${body}\n      </Report>\n    </article>\n  \"\"\""
        ));
        assert_eq!(lexical_payloads(input), lexical_payloads(&output));
        assert_eq!(output, formatted(&output));
    }

    #[test]
    fn wide_jsx_opening_tags_are_measured_at_the_literal_body_indentation() {
        let input = concat!(
            "def main() ret String =\n",
            "  return call render ui(value: jsx\"\"\"<Cards.Card title=\"Quarterly revenue review\" ",
            "subtitle=\"Prepared for the finance committee\"><p>Ready</p></Cards.Card>\"\"\")\n",
            "\n",
            "def other() ret String =\n",
            "  return call render ui(value: jsx\"\"\"<Cards.Card title=\"Quarterly revenue review\" ",
            "subtitle=\"Prepared for the finance committee\" owner=\"Lina\"><p>Ready</p></Cards.Card>\"\"\")\n",
        );
        let output = formatted(input);
        assert_eq!(
            output,
            concat!(
                "def main() ret String =\n",
                "  return call render ui(\n",
                "    value: jsx\"\"\"\n",
                "      <Cards.Card title=\"Quarterly revenue review\" subtitle=\"Prepared for the finance committee\">\n",
                "        <p>Ready</p>\n",
                "      </Cards.Card>\n",
                "    \"\"\"\n",
                "  )\n",
                "\n",
                "def other() ret String =\n",
                "  return call render ui(\n",
                "    value: jsx\"\"\"\n",
                "      <Cards.Card\n",
                "        title=\"Quarterly revenue review\"\n",
                "        subtitle=\"Prepared for the finance committee\"\n",
                "        owner=\"Lina\"\n",
                "      >\n",
                "        <p>Ready</p>\n",
                "      </Cards.Card>\n",
                "    \"\"\"\n",
                "  )\n",
            )
        );
        assert!(
            output
                .lines()
                .all(|line| line.chars().count() <= DEFAULT_LINE_WIDTH)
        );
        assert_eq!(lexical_payloads(input), lexical_payloads(&output));
        assert_eq!(output, formatted(&output));
    }

    #[test]
    fn a_long_header_breaks_into_clause_lines_and_keeps_short_effects_inline() {
        let input = "def main(routes of ApplicationUrls, output writer of FileWrite) ret Outcome of WriteReceipt because FileWriteIssue requires [FileWrite] =
  return perfect with call save file(content: [], to: destination, using: writer)
";
        let output = formatted(input);
        assert!(output.starts_with(
            "def main(routes of ApplicationUrls, output writer of FileWrite)
    ret Outcome of WriteReceipt because FileWriteIssue
    requires [FileWrite] =
  return perfect with call save file(content: [], to: destination, using: writer)
"
        ));
        // Parameters that do not fit on the first line go one per line, four spaces in.
        let wide = formatted(
            "def main(routes of ApplicationUrls, output writer of FileWrite, cache of FileWrite, journal of FileWrite) ret Outcome of WriteReceipt because FileWriteIssue requires [FileWrite] =
  return 1
",
        );
        assert_eq!(
            wide,
            "def main(
    routes of ApplicationUrls,
    output writer of FileWrite,
    cache of FileWrite,
    journal of FileWrite
)
    ret Outcome of WriteReceipt because FileWriteIssue
    requires [FileWrite] =
  return 1
"
        );
        assert!(!output.contains(
            "requires [
"
        ));
        assert!(output.lines().all(|line| line.chars().count() <= 100));
        assert_eq!(output, formatted(&output));
    }

    #[test]
    fn an_element_of_a_broken_group_is_measured_with_what_shares_its_line() {
        let text = "def main() ret Int =\n  let values be [(66642532223666110388073584791 times (-142353581 minus ((-3371350783 minus 10) plus -3))), (-3439466690 minus 5)]\n  return 0\n";
        let once = formatted(text);
        assert_eq!(
            once,
            "def main() ret Int =\n  let values be [\n    (66642532223666110388073584791 times (-142353581 minus ((-3371350783 minus 10) plus -3))),\n    (-3439466690 minus 5)\n  ]\n  return 0\n"
        );
        assert_eq!(formatted(&once), once);
    }

    #[test]
    fn a_part_still_too_long_breaks_inside_its_own_parentheses() {
        let text = "def main() ret Int =\n  return when 1 > 2 then 3 otherwise (when \"a text long enough to fill most of a line\" == \"another text that is also rather long\" then 4 otherwise 5)\n";
        assert_eq!(
            formatted(text),
            "def main() ret Int =\n  return (\n    when 1 > 2\n    then 3\n    otherwise (\n      when \"a text long enough to fill most of a line\" == \"another text that is also rather long\"\n      then 4\n      otherwise 5\n    )\n  )\n"
        );
        let call = "def main() ret Int =\n  return when 1 > 2 then (call combined total(first: \"a first argument with a long text\", second: \"a second argument that is long too\", third: 3)) otherwise 0\n";
        assert_eq!(
            formatted(call),
            "def main() ret Int =\n  return (\n    when 1 > 2\n    then (\n      call combined total(\n        first: \"a first argument with a long text\",\n        second: \"a second argument that is long too\",\n        third: 3\n      )\n    )\n    otherwise 0\n  )\n"
        );
        assert_eq!(formatted(&formatted(call)), formatted(call));
    }

    #[test]
    fn a_group_that_fits_is_joined_unless_it_ends_with_a_comma() {
        let input = "def main() ret Int =
  return call add(
       first: 1,
 second: 2
      )
";
        assert_eq!(
            formatted(input),
            "def main() ret Int =
  return call add(first: 1, second: 2)
"
        );
        // A trailing comma keeps one element per line, with deterministic indentation.
        let kept = "def main() ret Int =
  return call add(
       first: 1,
 second: 2,
      )
";
        assert_eq!(
            formatted(kept),
            "def main() ret Int =
  return call add(
    first: 1,
    second: 2,
  )
"
        );
    }

    #[test]
    fn formatter_is_idempotent() {
        let input = "def main( ) ret Int =
      return (1+2)*3
";
        let once = formatted(input);
        let twice = formatted(&once);
        assert_eq!(once, twice);
    }

    #[test]
    fn nested_patterns_keep_their_layout() {
        // Design 117: a payload or tuple position holds any pattern.
        let input = "type Color is either\n  Red\n  or Green\ntype Shape is either\n  Line with Color\n  or Both with Pair of Color and Color\ndef describe(of shape of Option of Shape) ret Int =\n  return when shape\n    is present with Shape.Line with Color.Red then\n      yield 1\n    is present with Shape.Both with (left, _) where left is Color.Green then\n      yield 2\n    is present with _ then\n      yield 3\n    is absent then\n      yield 0\n";
        let once = formatted(input);
        assert_eq!(once, input);
        assert_eq!(once, formatted(&once));
    }

    #[test]
    fn nested_width_breaks_are_idempotent_in_one_pass() {
        let input = include_str!("../../../fixtures/formatting/nested-formatting.rava");
        let once = formatted(input);
        assert_eq!(once, formatted(&once));
    }

    #[test]
    fn final_layout_respects_lexer_limits() {
        let mut text = String::from(
            "type Tree with any T is either\n  Leaf with T\n  or Branch with Pair of (Tree of (T)) and (Tree of (T))\ndef main() ret Int =\n",
        );
        // Enough lines that the source is within the token limit and its laid-out form is not.
        for i in 0..3400 {
            text.push_str(&format!("  let t{i} as Tree of (Int) be Branch with ((Branch with ((Leaf with 57), (Branch with ((Leaf with -38), (Leaf with 34))))), (Leaf with 52))\n"));
        }
        text.push_str("  return 42\n");
        let original = source("trees.rava", &text);
        rava_compiler::compile(&original).unwrap();
        let first = format_once(&original, FormatOptions::canonical()).unwrap();
        let layout = rava_syntax::lex(&source("first.rava", &first.text)).unwrap_err();
        assert_eq!(layout.code, "E_LIMIT");
        let errors = format(&original, FormatOptions::canonical()).unwrap_err();
        assert_eq!(errors[0].code, "E_FORMAT");
        for label in &errors[0].labels {
            original.slice(label.span).unwrap();
        }
    }

    #[test]
    fn generated_layout_errors_belong_to_the_original_snapshot() {
        let mut text = String::from("def main() ret Int =\n");
        for i in 0..5 {
            text.push_str(&format!("  let a{i} be [{}]\n", vec!["1"; 14000].join(",")));
        }
        text.push_str("  return 42\n");
        let mut store = SourceStore::default();
        store
            .add("other.rava", b"", SourceLimit::default())
            .unwrap();
        let original = store
            .add("lists.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        rava_syntax::parse(&original).unwrap();
        let errors = format(&original, FormatOptions::canonical()).unwrap_err();
        assert_eq!(errors[0].code, "E_FORMAT");
        let sources = rava_diagnostics::Sources::new([original.as_ref()]);
        let json = rava_diagnostics::diagnostic_json(&sources, &errors[0]);
        assert_eq!(json["source"], "lists.rava");
        assert!(!errors[0].labels.is_empty());
        for label in &errors[0].labels {
            original.slice(label.span).unwrap();
        }
        for fact in &errors[0].explanation.as_ref().unwrap().facts {
            if let Some(span) = fact.origin {
                original.slice(span).unwrap();
            }
        }
        errors[0].explanation.as_ref().unwrap().validate().unwrap();
    }

    #[test]
    fn invalid_source_is_not_formatted() {
        let source = source(
            "bad.rava",
            "def main( ret Int =
  return 42
",
        );
        let diagnostics = format(&source, FormatOptions::canonical()).unwrap_err();
        assert!(diagnostics.iter().any(|d| d.code == "E_PARSE"));
    }

    fn visit_rava(root: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(root) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit_rava(&path, out);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "rava")
            {
                out.push(path);
            }
        }
    }

    #[test]
    fn zed_dogfood_examples_get_structured_layout_under_soft_width() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let replacement =
            std::fs::read_to_string(root.join("examples/native/narrative-replacement.rava"))
                .unwrap();
        let replacement = formatted(&replacement);
        assert!(
            replacement
                .lines()
                .all(|line| line.chars().count() <= DEFAULT_LINE_WIDTH)
        );
        assert!(replacement.contains(
            "  let input be DataTree {\n    root: DataNode.ObjectNode with (\n      a dictionary of String to DataNode with {"
        ));
        assert!(replacement.contains("\"name\": ("));
        assert!(replacement.contains("DataNode.StringNode with \"Lina\""));
        assert_eq!(replacement, formatted(&replacement));

        let report = std::fs::read_to_string(root.join("examples/media/report.rava")).unwrap();
        let report = formatted(&report);
        assert!(
            report
                .lines()
                .all(|line| line.chars().count() <= DEFAULT_LINE_WIDTH)
        );
        assert!(report.contains(
            "  let page be jsx\"\"\"\n    <article>\n      <Report title=\"Review\">\n        ${top}\n        ${body}\n      </Report>\n    </article>\n  \"\"\""
        ));
        assert_eq!(report, formatted(&report));
    }

    #[test]
    fn every_repository_example_formats_idempotently_and_preserves_semantics() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut paths = Vec::new();
        visit_rava(&root.join("examples"), &mut paths);
        visit_rava(&root.join("docs/spec/v0.1/examples"), &mut paths);
        paths.sort();
        paths.dedup();
        // examples/text-tools adds its four programs, three module files
        // and the workaround; examples/learn adds the first lesson's program.
        assert_eq!(
            paths.len(),
            125,
            "update the qualified formatter corpus deliberately"
        );

        for path in paths {
            let text = std::fs::read_to_string(&path).unwrap();
            let original = source(path.to_str().unwrap(), &text);
            let first = format(&original, FormatOptions::canonical())
                .unwrap_or_else(|diagnostics| panic!("{path:?}: {diagnostics:?}"));
            let formatted_source = source(path.to_str().unwrap(), &first.text);
            let second = format(&formatted_source, FormatOptions::canonical()).unwrap();
            assert_eq!(first.text, second.text, "not idempotent: {path:?}");
            // Sorting the import block is the one reordering formatting may make.
            assert!(
                with_added_parentheses(
                    &lexical_payloads(&sorted_imports(&text)),
                    &lexical_payloads(&first.text)
                ),
                "changed lexical payload: {path:?}"
            );
            let compile_identity = |result: Result<_, Vec<Diagnostic>>| {
                result.map(|_| Vec::new()).unwrap_or_else(|diagnostics| {
                    diagnostics
                        .into_iter()
                        .map(|diagnostic| {
                            (
                                diagnostic.code,
                                diagnostic.rule,
                                diagnostic.message,
                                diagnostic.severity,
                            )
                        })
                        .collect::<Vec<_>>()
                })
            };
            assert_eq!(
                compile_identity(rava_compiler::compile(&original)),
                compile_identity(rava_compiler::compile(&formatted_source)),
                "formatting changed compiler outcome: {path:?}"
            );
        }
    }
}

#[cfg(test)]
mod format_final_tests;

#[cfg(test)]
mod header_tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};

    fn formatted(text: &str) -> String {
        let source = SourceStore::default()
            .add("header.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        format(&source, FormatOptions::canonical()).unwrap().text
    }

    #[test]
    fn a_header_that_fits_stays_on_one_line() {
        let text = "def main() ret Int =\n  return 1\n";
        assert_eq!(formatted(text), text);
    }

    #[test]
    fn a_long_header_breaks_into_clause_lines() {
        let text = "def main(supplied of List of String) ret Outcome of (List of String) because String requires [Console] =\n  return perfect with supplied\n";
        assert_eq!(
            formatted(text),
            "def main(supplied of List of String)\n    ret Outcome of (List of String) because String\n    requires [Console] =\n  return perfect with supplied\n"
        );
    }

    #[test]
    fn too_many_parameters_go_one_per_line_and_because_lines_up_under_its_type() {
        let text = "def prepare meeting report(from audio of List of String, using speech of String, through language of String, to destination of String) ret Outcome of (Dictionary of String to (List of String)) because List of String requires [] =\n  return imperfect with [\"x\"]\n";
        assert_eq!(
            formatted(text),
            "def prepare meeting report(\n    from audio of List of String,\n    using speech of String,\n    through language of String,\n    to destination of String\n)\n    ret Outcome of (Dictionary of String to (List of String))\n        because List of String\n    requires [] =\n  return imperfect with [\"x\"]\n"
        );
    }

    #[test]
    fn a_long_condition_breaks_at_its_operators_inside_added_parentheses() {
        let text = "def main() ret Bool =\n  let eligible be 1 < 2 and \"applicant income\" == \"minimum income for this year\" and not false and 3 >= 2\n  return eligible\n";
        assert_eq!(
            formatted(text),
            "def main() ret Bool =\n  let eligible be (\n    1 < 2\n    and \"applicant income\" == \"minimum income for this year\"\n    and not false\n    and 3 >= 2\n  )\n  return eligible\n"
        );
    }

    #[test]
    fn a_group_that_fits_is_joined_unless_it_ends_with_a_comma() {
        assert_eq!(
            formatted("def main() ret List of Int =\n  return [\n    1,\n    2\n  ]\n"),
            "def main() ret List of Int =\n  return [1, 2]\n"
        );
        let kept = "def main() ret List of Int =\n  return [\n    1,\n    2,\n  ]\n";
        assert_eq!(formatted(kept), kept);
    }

    #[test]
    fn a_trailing_comma_keeps_one_parameter_per_line() {
        let text = "def total(left of Int, right of Int,) ret Int =\n  return left + right\n";
        assert_eq!(
            formatted(text),
            "def total(\n    left of Int,\n    right of Int,\n)\n    ret Int =\n  return left + right\n"
        );
    }
}
