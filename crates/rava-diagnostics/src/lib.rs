//! Shared, bounded human and machine presentations of compiler-owned facts.
#![forbid(unsafe_code)]
use rava_source::{Diagnostic, FileId, RevisionId, Severity, SourceSnapshot, Span};
use std::{collections::BTreeMap, fmt::Write as _, io::IsTerminal, ops::Range};
use unicode_width::UnicodeWidthStr;
mod library_evidence;
pub mod machine;
pub mod native;
pub mod test_sources;
pub mod wire;
mod wire_decode;
pub use machine::diagnostic_json;

pub const MAX_FIELD: usize = 4096;
pub const EXCERPT_WIDTH: usize = 120;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Color {
    #[default]
    Auto,
    Always,
    Never,
}
impl Color {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "always" => Some(Self::Always),
            "never" => Some(Self::Never),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Never => "never",
        }
    }
    pub fn enabled(self, terminal: bool, dumb: bool, no_color: bool) -> bool {
        match self {
            Self::Always => true,
            Self::Never => false,
            Self::Auto => terminal && !dumb && !no_color,
        }
    }
    pub fn stderr(self) -> bool {
        self.enabled(
            std::io::stderr().is_terminal(),
            std::env::var("TERM").is_ok_and(|s| s == "dumb"),
            std::env::var_os("NO_COLOR").is_some_and(|s| !s.is_empty()),
        )
    }
}

#[derive(Default)]
pub struct Sources<'a>(BTreeMap<(FileId, RevisionId), &'a SourceSnapshot>);
impl<'a> Sources<'a> {
    pub fn new(sources: impl IntoIterator<Item = &'a SourceSnapshot>) -> Self {
        Self(
            sources
                .into_iter()
                .map(|s| ((s.file(), s.revision()), s))
                .collect(),
        )
    }
    pub fn get(&self, span: Span) -> Option<&'a SourceSnapshot> {
        self.0.get(&(span.file(), span.revision())).copied()
    }
}

fn needs_escape(ch: char) -> bool {
    ch.is_control()
        || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
fn escaped(ch: char) -> String {
    if needs_escape(ch) {
        format!("\\u{{{:x}}}", ch as u32)
    } else {
        ch.to_string()
    }
}
pub fn text(value: &str) -> String {
    let mut out = String::new();
    for (i, ch) in value.chars().enumerate() {
        if i == MAX_FIELD {
            out.push('…');
            break;
        }
        out.push_str(&escaped(ch));
    }
    out
}
fn paint(value: &str, style: &str, color: bool) -> String {
    if color && !value.is_empty() {
        format!("\x1b[{style}m{value}\x1b[0m")
    } else {
        value.into()
    }
}

/// Plain text annotated by backticks in compiler-authored messages. Source text
/// is escaped before terminal-owned SGR sequences are introduced.
fn prose(value: &str, color: bool) -> String {
    let value = text(value);
    if !color {
        return value;
    }
    value
        .split('`')
        .enumerate()
        .map(|(i, s)| {
            if i % 2 == 1 {
                format!("`{}`", paint(s, "1", true))
            } else {
                s.into()
            }
        })
        .collect()
}

/// One line's original bytes, with a byte-relative marked range.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Excerpt {
    pub line: usize,
    pub source: String,
    pub mark: Range<usize>,
    pub column_offset: usize,
    pub omitted_before: bool,
    pub omitted_after: bool,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocatedLabel {
    pub source: String,
    pub first: Excerpt,
    pub last: Option<Excerpt>,
    pub line_end: usize,
}

pub fn locate(source: &SourceSnapshot, span: Span) -> Option<LocatedLabel> {
    if source.file() != span.file() || source.revision() != span.revision() {
        return None;
    }
    source.slice(span).ok()?;
    let first = source.position(span.range().start).ok()?;
    // Half-open ranges ending at the next line's start belong to the prior line.
    let end_byte = if span.range().is_empty() {
        span.range().end
    } else {
        source.text()[..span.range().end]
            .char_indices()
            .next_back()?
            .0
    };
    let end = source.position(end_byte).ok()?;
    let make = |line: usize, start: usize, finish: Option<usize>| -> Option<Excerpt> {
        let raw = source.line_text(line)?;
        let raw = raw.trim_end_matches(['\r', '\n']);
        Some(compact(Excerpt {
            line,
            source: raw.into(),
            mark: start.min(raw.len())..finish.unwrap_or(raw.len()).min(raw.len()),
            column_offset: 0,
            omitted_before: false,
            omitted_after: false,
        }))
    };
    let first_text = source.line_text(first.line)?;
    let first_line_start = span.range().start.checked_sub(first.byte_column - 1)?;
    let first_end = span
        .range()
        .end
        .saturating_sub(first_line_start)
        .min(first_text.len());
    let first_excerpt = make(first.line, first.byte_column - 1, Some(first_end))?;
    let last = if end.line != first.line {
        let line_start = end_byte.checked_sub(end.byte_column - 1)?;
        Some(make(
            end.line,
            0,
            Some(span.range().end.saturating_sub(line_start)),
        )?)
    } else {
        None
    };
    Some(LocatedLabel {
        source: source.name().into(),
        first: first_excerpt,
        last,
        line_end: end.line,
    })
}

/// Store a bounded raw window while keeping tab stops and byte-relative marks.
fn compact(mut excerpt: Excerpt) -> Excerpt {
    if excerpt.source.chars().take(MAX_FIELD + 1).count() <= MAX_FIELD {
        return excerpt;
    }
    let start = excerpt.source[..excerpt.mark.start]
        .char_indices()
        .rev()
        .take(MAX_FIELD / 4)
        .last()
        .map_or(0, |(byte, _)| byte);
    let end = excerpt.source[start..]
        .char_indices()
        .nth(MAX_FIELD - 1)
        .map_or(excerpt.source.len(), |(byte, _)| start + byte);
    let prefix = &excerpt.source[..start];
    let mut column = 0;
    let mut previous = 0;
    for (byte, ch) in prefix.char_indices().filter(|(_, ch)| needs_escape(*ch)) {
        column += UnicodeWidthStr::width(&prefix[previous..byte]);
        column += if ch == '\t' {
            4 - column % 4
        } else {
            escaped(ch).len()
        };
        previous = byte + ch.len_utf8();
    }
    column += UnicodeWidthStr::width(&prefix[previous..]);
    excerpt.column_offset = column % 4;
    excerpt.omitted_before = start > 0;
    excerpt.omitted_after = end < excerpt.source.len();
    excerpt.mark = excerpt.mark.start - start..excerpt.mark.end.min(end) - start;
    excerpt.source = excerpt.source[start..end].into();
    excerpt
}

/// Map escaped source cells back to original bytes. Combining marks stay attached
/// to the preceding cell and escaped controls are never clipped internally.
fn cells(line: &str, initial_column: usize) -> Vec<(usize, usize, String, usize)> {
    let mut out: Vec<(usize, usize, String, usize)> = Vec::new();
    let mut column = initial_column;
    for (byte, ch) in line.char_indices() {
        let display = if ch == '\t' {
            " ".repeat(4 - column % 4)
        } else {
            escaped(ch)
        };
        let width = UnicodeWidthStr::width(display.as_str());
        let joins = width == 0
            || out.last().is_some_and(|last| {
                last.2.ends_with('\u{200d}')
                    || matches!(ch, '\u{1f3fb}'..='\u{1f3ff}')
                    || (matches!(ch, '\u{1f1e6}'..='\u{1f1ff}')
                        && last.2.chars().count() == 1
                        && last
                            .2
                            .chars()
                            .all(|c| matches!(c, '\u{1f1e6}'..='\u{1f1ff}')))
            });
        if joins && let Some(last) = out.last_mut() {
            column -= last.3;
            last.1 = byte + ch.len_utf8();
            last.2.push_str(&display);
            last.3 = UnicodeWidthStr::width(last.2.as_str());
            column += last.3;
        } else {
            out.push((byte, byte + ch.len_utf8(), display, width));
            column += width;
        }
    }
    out
}

fn excerpt(
    out: &mut String,
    original: &Excerpt,
    gutter: usize,
    annotation: &str,
    color: bool,
    warning: bool,
    slot: Option<&str>,
) {
    let mut annotated = original.clone();
    let inline_slot = slot.is_some()
        && original.mark.is_empty()
        && original.source.is_char_boundary(original.mark.start);
    if inline_slot {
        let at = original.mark.start;
        let space = if original.source[..at]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace())
        {
            " "
        } else {
            ""
        };
        let insertion = format!("{space}⟨{}⟩", slot.unwrap_or("expression"));
        annotated.source.insert_str(at, &insertion);
        annotated.mark = at + space.len()..at + insertion.len();
    }
    let line = if inline_slot { &annotated } else { original };
    let cells = cells(&line.source, line.column_offset);
    let focus = cells
        .iter()
        .take_while(|c| c.1 <= line.mark.start)
        .map(|c| c.3)
        .sum::<usize>();
    let left = focus.saturating_sub(40);
    let mut column = 0;
    let mut display = String::new();
    let mut mark_start = None;
    let mut mark_end = 0;
    let mut shown = 0;
    let mut cropped_left = line.omitted_before;
    let mut cropped_right = line.omitted_after;
    for (start, end, cell, width) in cells {
        let original_col = column;
        column += width;
        if column <= left && width != 0 {
            cropped_left = true;
            continue;
        }
        if shown + width > EXCERPT_WIDTH.saturating_sub(gutter + 9) {
            cropped_right = true;
            break;
        }
        if mark_start.is_none() && end > line.mark.start {
            mark_start = Some(shown);
        }
        if start < line.mark.end && end > line.mark.start {
            mark_end = shown + width;
        }
        if line.mark.is_empty() && original_col >= focus && mark_start.is_none() {
            mark_start = Some(shown);
        }
        let marked = start < line.mark.end && end > line.mark.start;
        display.push_str(&paint(
            &cell,
            if warning { "33" } else { "31" },
            color && marked,
        ));
        shown += width;
    }
    let prefix = if cropped_left { "..." } else { "" };
    let suffix = if cropped_right { "..." } else { "" };
    let mark_start = mark_start.unwrap_or(shown);
    let count = mark_end.saturating_sub(mark_start).max(1);
    let _ = writeln!(out, " {:>gutter$}  {prefix}{display}{suffix}", line.line);
    if inline_slot {
        return;
    }
    let caret = paint(&"^".repeat(count), if warning { "33" } else { "31" }, color);
    let _ = write!(
        out,
        "{}{caret}",
        " ".repeat(gutter + 3 + prefix.len() + mark_start)
    );
    if !annotation.is_empty() {
        let _ = write!(out, " {}", prose(annotation, color));
    }
    out.push('\n');
}

fn label(
    out: &mut String,
    located: &LocatedLabel,
    annotation: &str,
    color: bool,
    warning: bool,
    slot: Option<&str>,
) {
    let gutter = located.line_end.to_string().len();
    excerpt(
        out,
        &located.first,
        gutter,
        annotation,
        color,
        warning,
        slot,
    );
    if let Some(last) = &located.last {
        if last.line > located.first.line + 1 {
            let _ = writeln!(out, "{}...", " ".repeat(gutter + 3));
        }
        excerpt(out, last, gutter, "", color, warning, None);
    }
}
fn footer(located: &LocatedLabel) -> String {
    if located.line_end > located.first.line {
        format!(
            "{} · lines {}–{}",
            text(&located.source),
            located.first.line,
            located.line_end
        )
    } else {
        format!("{} · line {}", text(&located.source), located.first.line)
    }
}

/// Render with an optional already-resolved primary location (native source sites).
pub fn human_located(
    d: &Diagnostic,
    sources: &Sources<'_>,
    color: bool,
    primary_location: Option<&LocatedLabel>,
) -> String {
    debug_assert!(
        d.explanation.as_ref().is_none_or(|e| e.validate().is_ok()),
        "incomplete production evidence: {d:?}"
    );
    let mut out = String::new();
    let warning = d.severity == Severity::Warning;
    let headline = format!(
        "{}{}",
        if warning { "Warning: " } else { "" },
        text(&d.message)
    );
    let _ = writeln!(out, "{}", paint(&headline, "1", color));
    let primary = d.labels.iter().find(|l| l.primary).or(d.labels.first());
    let resolved = primary.and_then(|l| sources.get(l.span).and_then(|s| locate(s, l.span)));
    let located = primary_location.or(resolved.as_ref());
    let show_source = d.explanation.as_ref().is_none_or(|e| {
        e.source_presentation == rava_source::diagnostic::SourcePresentation::Excerpt
    });
    if let Some(located) = located.filter(|_| show_source) {
        out.push('\n');
        label(
            &mut out,
            located,
            primary.map_or("", |l| l.message.as_str()),
            color,
            warning,
            d.explanation.as_ref().and_then(|e| {
                e.facts.iter().find_map(|f| match &f.value {
                    rava_source::diagnostic::FactValue::Insertion { expected } => {
                        Some(expected.as_deref().unwrap_or("expression"))
                    }
                    _ => None,
                })
            }),
        );
    } else if primary.is_some() && show_source {
        out.push_str("\nSource excerpt unavailable.\n");
    }
    let secondary: Vec<_> = d
        .labels
        .iter()
        .filter(|l| !primary.is_some_and(|p| std::ptr::eq(*l, p)))
        .collect();
    for other in secondary.iter().take(3) {
        out.push('\n');
        if let Some(at) = sources.get(other.span).and_then(|s| locate(s, other.span)) {
            // A related place is headed by where it is; only the error's own place gets the
            // closing footer, so the last location a reader sees is the error's.
            let place = if located.is_some_and(|primary| primary.source == at.source) {
                format!("Line {}:", at.first.line)
            } else {
                format!("{}, line {}:", text(&at.source), at.first.line)
            };
            let _ = writeln!(out, "{place}");
            if show_source {
                label(&mut out, &at, &other.message, color, warning, None);
            }
        } else {
            let _ = writeln!(
                out,
                "{}\nSource excerpt unavailable.",
                prose(&other.message, color)
            );
        }
    }
    if let Some(explanation) = &d.explanation
        && explanation.reason == rava_source::diagnostic::Reason::BackendTool
    {
        for fact in &explanation.facts {
            if let rava_source::diagnostic::FactValue::External { detail, .. } = &fact.value
                && !detail.is_empty()
            {
                out.push_str("\nTool output:\n\n");
                for line in detail.lines().take(8) {
                    let _ = writeln!(out, "    {}", text(line));
                }
            }
        }
    }
    if let Some(explanation) = &d.explanation {
        library_evidence::write(&mut out, explanation);
    }
    for note in d.notes.iter().filter(|n| !n.is_empty()).take(2) {
        let _ = write!(out, "\n{}\n", prose(note, color));
    }
    if let Some(explanation) = &d.explanation {
        for proposal in explanation.proposals.iter().take(3) {
            if !proposal.message.is_empty() {
                let _ = write!(out, "\n{}\n", prose(&proposal.message, color));
            }
            if let Some(assumption) = &proposal.assumption {
                let _ = writeln!(out, "{}", prose(assumption, color));
            }
            if !proposal.preview.is_empty() {
                out.push('\n');
                let mut offset = 0;
                for line in proposal.preview.split_inclusive('\n').take(12) {
                    let raw = line.trim_end_matches(['\n', '\r']);
                    out.push_str("    ");
                    for (i, (byte, ch)) in raw.char_indices().enumerate() {
                        if i == MAX_FIELD {
                            out.push('…');
                            break;
                        }
                        let changed = proposal
                            .preview_changes
                            .iter()
                            .any(|r| r.contains(&(offset + byte)));
                        out.push_str(&paint(&escaped(ch), "32", color && changed));
                    }
                    out.push('\n');
                    offset += line.len();
                }
            }
        }
    }
    if secondary.len() > 3 || d.notes.len() > 2 {
        let _ = write!(
            out,
            "\n{} more locations and {} more notes are available with --json.\n",
            secondary.len().saturating_sub(3),
            d.notes.len().saturating_sub(2)
        );
    }
    if let Some(located) = located {
        let _ = write!(out, "\n{}\n", footer(located));
    }
    out
}
pub fn human(d: &Diagnostic, sources: &Sources<'_>, color: bool) -> String {
    human_located(d, sources, color, None)
}

/// LSP diagnostic text has no terminal styles or terminal source layout.
pub fn message(d: &Diagnostic) -> String {
    debug_assert!(
        d.explanation.as_ref().is_none_or(|e| e.validate().is_ok()),
        "incomplete production evidence: {d:?}"
    );
    let mut parts = vec![d.message.to_string()];
    if let Some(primary) = d.labels.iter().find(|l| l.primary).or(d.labels.first())
        && !primary.message.is_empty()
        && primary.message != d.message.as_ref()
    {
        parts.push(primary.message.clone());
    }
    parts.extend(d.notes.iter().filter(|n| !n.is_empty()).cloned());
    if let Some(explanation) = &d.explanation {
        for p in &explanation.proposals {
            if !p.message.is_empty() {
                parts.push(p.message.clone());
            }
            if let Some(a) = &p.assumption {
                parts.push(a.clone());
            }
            if !p.preview.is_empty() {
                parts.push(p.preview.clone());
            }
        }
    }
    parts
        .join("\n\n")
        .split('\n')
        .map(text)
        .collect::<Vec<_>>()
        .join("\n")
}
