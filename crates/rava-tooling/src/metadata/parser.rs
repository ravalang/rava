//! Opt-in comment attachment and bounded directive parsing.
use super::retention::Memory;
use super::{diagnostic, limit, source_map::Segment, *};
use rava_compiler::permissions::{MAX_GRANT_PURPOSE_BYTES, grant_label};
use rava_source::identity::SymbolKey;
use std::{
    collections::{BTreeMap, BTreeSet},
    mem::size_of,
};

/// Compiler-owned top-level location, including the public keyword when present.
#[derive(Clone, Debug)]
pub struct AttachmentTarget {
    pub key: SymbolKey,
    pub declaration: Span,
    pub function: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Prose {
    pub text: String,
    pub origin: Span,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Section {
    Documented(Prose),
    Inapplicable(Prose),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExampleMode {
    Check,
    Test,
    Illustrative,
}
impl ExampleMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Test => "test",
            Self::Illustrative => "illustrative",
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Example {
    pub id: String,
    pub mode: ExampleMode,
    pub text: String,
    pub origin: Span,
    pub segments: Vec<Segment>,
}
/// Why an entry needs one of its grants: `## @grant LABEL TEXT`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrantPurpose {
    pub label: String,
    pub text: String,
    pub origin: Span,
}
#[derive(Clone, Debug)]
pub struct Attachment {
    pub owner: SymbolKey,
    pub origin: Span,
    pub documentation: Option<Prose>,
    pub capabilities: Option<Vec<String>>,
    pub since: Option<String>,
    pub profiles: Option<Vec<String>>,
    pub sections: BTreeMap<String, Section>,
    pub examples: Vec<Example>,
    pub test: bool,
    /// The purposes an entry gives for its grants, in order.
    pub grants: Vec<GrantPurpose>,
}
impl Attachment {
    pub fn complete(&self) -> bool {
        self.capabilities.is_some()
            && self.since.is_some()
            && self.profiles.as_ref().is_some_and(|p| !p.is_empty())
            && SECTIONS.iter().all(|s| self.sections.contains_key(*s))
            && self
                .examples
                .iter()
                .any(|e| e.mode != ExampleMode::Illustrative)
    }
}

#[derive(Clone, Copy)]
struct Line<'a> {
    body: &'a str,
    full: &'a str,
    original: Span,
    comment: Span,
    end: usize,
}

fn fail(source: &SourceSnapshot, at: Span, detail: &str) -> Diagnostic {
    diagnostic(source, at, Reason::MetadataDirective, detail)
}
fn line<'a>(source: &'a SourceSnapshot, comment: Span) -> Option<Line<'a>> {
    let raw = source.slice(comment).ok()?;
    let start = comment.range().start;
    if start != 0 && !matches!(source.text().as_bytes()[start - 1], b'\n' | b'\r') {
        return None;
    }
    let stripped = raw.strip_prefix("##")?;
    let body = stripped.strip_prefix(' ').unwrap_or(stripped);
    let content = comment.range().end - body.len();
    let mut end = comment.range().end;
    if source.text().as_bytes().get(end) == Some(&b'\r') {
        end += 1;
    }
    if source.text().as_bytes().get(end) == Some(&b'\n') {
        end += 1;
    }
    let original = source.span(content..end).ok()?;
    Some(Line {
        body,
        full: source.slice(original).ok()?,
        original,
        comment,
        end,
    })
}

/// Comments are lexer-produced, ordered spans from this exact retained source.
/// Text inside strings/native literals consequently cannot opt in to metadata.
pub fn parse(
    source: &SourceSnapshot,
    comments: &[Span],
    declarations: &[AttachmentTarget],
    budget: &mut RequestBudget,
) -> Result<Vec<Attachment>, Diagnostic> {
    let at = source.span(0..0).expect("source insertion point");
    parse_with_memory(
        source,
        comments,
        declarations,
        budget,
        &mut Memory::legacy(at),
    )
}

pub(super) fn parse_with_memory(
    source: &SourceSnapshot,
    comments: &[Span],
    declarations: &[AttachmentTarget],
    budget: &mut RequestBudget,
    memory: &mut Memory,
) -> Result<Vec<Attachment>, Diagnostic> {
    let at = source.span(0..0).expect("source insertion point");
    if declarations.len() > MAX_SYMBOLS {
        return Err(limit(
            source,
            at,
            "exported symbols",
            MAX_SYMBOLS,
            declarations.len(),
        ));
    }
    let mut targets = BTreeMap::new();
    for declaration in declarations {
        source.slice(declaration.declaration).map_err(|_| {
            diagnostic(
                source,
                at,
                Reason::MetadataStaleSource,
                "Declaration locations must belong to the retained source snapshot.",
            )
        })?;
        memory.map_entry::<usize, &AttachmentTarget>(targets.len())?;
        if targets
            .insert(declaration.declaration.range().start, declaration)
            .is_some()
        {
            return Err(diagnostic(
                source,
                declaration.declaration,
                Reason::MetadataReference,
                "A metadata attachment requires one distinct top-level declaration.",
            ));
        }
    }
    let mut previous = 0;
    for comment in comments {
        if source.slice(*comment).is_err() || comment.range().start < previous {
            return Err(diagnostic(
                source,
                at,
                Reason::MetadataStaleSource,
                "Comment locations must be ordered within the retained source snapshot.",
            ));
        }
        previous = comment.range().end;
    }
    let mut result = Vec::new();
    let mut index = 0;
    while index < comments.len() {
        let Some(marker) = line(source, comments[index]) else {
            index += 1;
            continue;
        };
        let Some(version) = marker.body.strip_prefix("@rava") else {
            index += 1;
            continue;
        };
        if !version.is_empty() && !version.starts_with(char::is_whitespace) {
            index += 1;
            continue;
        }
        if marker.body != "@rava 1" {
            return Err(diagnostic(
                source,
                marker.comment,
                Reason::MetadataVersion,
                "A metadata block must begin with exactly ## @rava 1.",
            ));
        }
        budget.blocks = budget.blocks.checked_add(1).ok_or_else(|| {
            limit(
                source,
                marker.comment,
                "metadata blocks",
                MAX_BLOCKS,
                usize::MAX,
            )
        })?;
        if budget.blocks > MAX_BLOCKS {
            return Err(limit(
                source,
                marker.comment,
                "metadata blocks",
                MAX_BLOCKS,
                budget.blocks,
            ));
        }
        let mut lines = Vec::new();
        let mut end = marker.end;
        if end - marker.comment.range().start > MAX_BLOCK_BYTES {
            return Err(limit(
                source,
                marker.comment,
                "metadata block bytes",
                MAX_BLOCK_BYTES,
                end - marker.comment.range().start,
            ));
        }
        index += 1;
        while index < comments.len() {
            let Some(next) = line(source, comments[index]) else {
                break;
            };
            if next.comment.range().start != end {
                break;
            }
            let bytes = next.end - marker.comment.range().start;
            if bytes > MAX_BLOCK_BYTES {
                return Err(limit(
                    source,
                    marker.comment,
                    "metadata block bytes",
                    MAX_BLOCK_BYTES,
                    bytes,
                ));
            }
            memory.push(&mut lines, next)?;
            end = next.end;
            index += 1;
        }
        let target = targets.get(&end).ok_or_else(|| {
            diagnostic(
                source,
                marker.comment,
                Reason::MetadataAttachment,
                "This documentation block needs a declaration immediately after it.",
            )
        })?;
        let origin = source
            .span(marker.comment.range().start..end)
            .expect("checked source range");
        let attachment = block(source, target, origin, &lines, budget, memory)?;
        memory.release(lines.capacity() * size_of::<Line<'_>>());
        drop(lines);
        memory.push(&mut result, attachment)?;
    }
    memory.release(Memory::map_storage::<usize, &AttachmentTarget>(
        targets.len(),
    ));
    Ok(result)
}

#[derive(Clone, Copy)]
struct Fence {
    marker: u8,
    length: usize,
}
fn opening(text: &str) -> Option<(Fence, &str)> {
    let trimmed = text.trim_start_matches(' ');
    if text.len() - trimmed.len() > 3 {
        return None;
    }
    let marker = *trimmed.as_bytes().first()?;
    if !matches!(marker, b'`' | b'~') {
        return None;
    }
    let length = trimmed.bytes().take_while(|b| *b == marker).count();
    if length < 3 {
        return None;
    }
    let info = trimmed[length..].trim();
    if marker == b'`' && info.contains('`') {
        return None;
    }
    Some((Fence { marker, length }, info))
}
fn closing(text: &str, fence: Fence) -> bool {
    opening(text).is_some_and(|(next, info)| {
        next.marker == fence.marker && next.length >= fence.length && info.is_empty()
    })
}
fn prose_end(lines: &[Line<'_>], start: usize) -> usize {
    let mut fence = None;
    for (index, line) in lines.iter().enumerate().skip(start) {
        if let Some(open) = fence {
            if closing(line.body, open) {
                fence = None;
            }
        } else if line.body.starts_with('@') {
            return index;
        } else if let Some((open, _)) = opening(line.body) {
            fence = Some(open);
        }
    }
    lines.len()
}
fn prose(
    source: &SourceSnapshot,
    lines: &[Line<'_>],
    memory: &mut Memory,
) -> Result<Option<Prose>, Diagnostic> {
    if lines.is_empty() || lines.iter().all(|line| line.body.trim().is_empty()) {
        return Ok(None);
    }
    let length = lines
        .iter()
        .fold(0usize, |total, line| total.saturating_add(line.full.len()));
    let mut text = memory.string(length)?;
    for line in lines {
        text.push_str(line.full);
    }
    let origin = source
        .span(lines[0].comment.range().start..lines[lines.len() - 1].end)
        .expect("checked prose range");
    Ok(Some(Prose { text, origin }))
}
fn strings(
    source: &SourceSnapshot,
    line: Line<'_>,
    text: &str,
    memory: &mut Memory,
) -> Result<Vec<String>, Diagnostic> {
    // A string uses at least two encoded bytes. Reserve decoded String/Vec
    // growth and the parser's reusable escape buffer before serde allocates.
    let count = text.len() / 2;
    let peak = text
        .len()
        .saturating_mul(8)
        .saturating_add(
            count
                .saturating_mul(2)
                .saturating_add(4)
                .saturating_mul(size_of::<String>()),
        )
        .saturating_add(count.saturating_mul(8));
    memory.reserve(peak)?;
    let mut values: Vec<String> = serde_json::from_str(text).map_err(|_| {
        fail(
            source,
            line.comment,
            "This directive requires a JSON string array.",
        )
    })?;
    let retained = values
        .capacity()
        .saturating_mul(size_of::<String>())
        .saturating_add(values.iter().map(String::capacity).sum::<usize>());
    if retained > peak {
        memory.reserve(retained - peak)?;
    } else {
        memory.release(peak - retained);
    }
    if values.iter().any(|s| s.trim().is_empty()) {
        return Err(fail(
            source,
            line.comment,
            "Directive array values must be nonempty strings.",
        ));
    }
    values.sort_unstable();
    if values.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(fail(
            source,
            line.comment,
            "Directive array values must be unique.",
        ));
    }
    Ok(values)
}

fn block(
    source: &SourceSnapshot,
    target: &AttachmentTarget,
    origin: Span,
    lines: &[Line<'_>],
    budget: &mut RequestBudget,
    memory: &mut Memory,
) -> Result<Attachment, Diagnostic> {
    let mut index = prose_end(lines, 0);
    let mut attachment = Attachment {
        owner: memory.copy(&target.key)?,
        origin,
        documentation: prose(source, &lines[..index], memory)?,
        capabilities: None,
        since: None,
        profiles: None,
        sections: BTreeMap::new(),
        examples: Vec::new(),
        test: false,
        grants: Vec::new(),
    };
    let mut seen = BTreeSet::new();
    let mut examples = BTreeSet::new();
    while index < lines.len() {
        let current = lines[index];
        let text = current.body.strip_prefix('@').ok_or_else(|| {
            fail(
                source,
                current.comment,
                "Prose after a metadata field needs an explicit section directive.",
            )
        })?;
        let (name, value) = text
            .split_once(char::is_whitespace)
            .map_or((text, ""), |(name, value)| (name, value.trim()));
        let repeatable = matches!(name, "example" | "grant");
        if !repeatable && !seen.contains(name) {
            memory.map_entry::<&str, ()>(seen.len())?;
        }
        if !repeatable && !seen.insert(name) {
            return Err(fail(
                source,
                current.comment,
                "Each metadata field or section may occur only once.",
            ));
        }
        let operation =
            matches!(name, "capabilities" | "since" | "profiles") || SECTIONS.contains(&name);
        if operation && !target.function {
            return Err(fail(
                source,
                current.comment,
                "Operation contract directives attach only to functions.",
            ));
        }
        index += 1;
        match name {
            "capabilities" => {
                attachment.capabilities = Some(strings(source, current, value, memory)?)
            }
            "profiles" => attachment.profiles = Some(strings(source, current, value, memory)?),
            "since" => {
                let peak = value.len().saturating_mul(8).saturating_add(8);
                memory.reserve(peak)?;
                let value: String = serde_json::from_str(value).map_err(|_| {
                    fail(source, current.comment, "@since requires one JSON string.")
                })?;
                if value.capacity() > peak {
                    memory.reserve(value.capacity() - peak)?;
                } else {
                    memory.release(peak - value.capacity());
                }
                if value.trim().is_empty() {
                    return Err(fail(
                        source,
                        current.comment,
                        "@since requires a nonempty introduction reference.",
                    ));
                }
                attachment.since = Some(value);
            }
            "grant" => {
                let (label, text) = value
                    .split_once(char::is_whitespace)
                    .map_or((value, ""), |(label, text)| (label, text.trim()));
                if !target.function {
                    return Err(fail(
                        source,
                        current.comment,
                        "@grant attaches only to a function.",
                    ));
                }
                if !grant_label(label) || text.is_empty() || text.len() > MAX_GRANT_PURPOSE_BYTES {
                    return Err(fail(
                        source,
                        current.comment,
                        "@grant needs an argument label and a purpose of at most 1,024 bytes.",
                    ));
                }
                if attachment.grants.iter().any(|g| g.label == label) {
                    return Err(fail(
                        source,
                        current.comment,
                        "Each grant label may have one @grant line.",
                    ));
                }
                let purpose = GrantPurpose {
                    label: memory.text(label)?,
                    text: memory.text(text)?,
                    origin: current.comment,
                };
                memory.push(&mut attachment.grants, purpose)?;
            }
            "test" => {
                if !value.is_empty() || !target.function {
                    return Err(fail(
                        source,
                        current.comment,
                        "@test has no arguments and attaches only to a function.",
                    ));
                }
                attachment.test = true;
            }
            "example" => {
                if attachment.examples.len() >= MAX_EXAMPLES_PER_DECLARATION {
                    return Err(limit(
                        source,
                        current.comment,
                        "examples per declaration",
                        MAX_EXAMPLES_PER_DECLARATION,
                        attachment.examples.len() + 1,
                    ));
                }
                if budget.examples >= MAX_EXAMPLES {
                    return Err(limit(
                        source,
                        current.comment,
                        "examples",
                        MAX_EXAMPLES,
                        budget.examples + 1,
                    ));
                }
                let mut words = value.split_ascii_whitespace();
                let id = words.next().unwrap_or("");
                let valid = !id.is_empty()
                    && id.len() <= 64
                    && id.as_bytes()[0].is_ascii_lowercase()
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
                if valid && !examples.contains(id) {
                    memory.map_entry::<&str, ()>(examples.len())?;
                }
                if !valid || !examples.insert(id) {
                    return Err(fail(
                        source,
                        current.comment,
                        "An example needs a unique lowercase ID of at most 64 ASCII characters.",
                    ));
                }
                let mode = match words.next() {
                    Some("check") => ExampleMode::Check,
                    Some("test") => ExampleMode::Test,
                    Some("illustrative") => ExampleMode::Illustrative,
                    _ => {
                        return Err(fail(
                            source,
                            current.comment,
                            "An example mode is check, test or illustrative.",
                        ));
                    }
                };
                if words.next().is_some() {
                    return Err(fail(
                        source,
                        current.comment,
                        "@example accepts exactly its ID and mode.",
                    ));
                }
                let (fence, info) =
                    lines
                        .get(index)
                        .and_then(|l| opening(l.body))
                        .ok_or_else(|| {
                            fail(
                                source,
                                current.comment,
                                "An example requires one following fenced Rava module.",
                            )
                        })?;
                if info != "rava" {
                    return Err(fail(
                        source,
                        lines[index].comment,
                        "An example fence must name rava.",
                    ));
                }
                index += 1;
                let start = index;
                let mut bytes = 0usize;
                while index < lines.len() && !closing(lines[index].body, fence) {
                    bytes = bytes.checked_add(lines[index].full.len()).ok_or_else(|| {
                        limit(
                            source,
                            current.comment,
                            "example bytes",
                            MAX_EXAMPLE_BYTES,
                            usize::MAX,
                        )
                    })?;
                    if bytes > MAX_EXAMPLE_BYTES {
                        return Err(limit(
                            source,
                            current.comment,
                            "example bytes",
                            MAX_EXAMPLE_BYTES,
                            bytes,
                        ));
                    }
                    index += 1;
                }
                if index == lines.len() {
                    return Err(fail(
                        source,
                        current.comment,
                        "The example's Rava fence needs a closing fence.",
                    ));
                }
                let total = budget.example_bytes.checked_add(bytes).ok_or_else(|| {
                    limit(
                        source,
                        current.comment,
                        "total example bytes",
                        MAX_EXAMPLE_TOTAL_BYTES,
                        usize::MAX,
                    )
                })?;
                if total > MAX_EXAMPLE_TOTAL_BYTES {
                    return Err(limit(
                        source,
                        current.comment,
                        "total example bytes",
                        MAX_EXAMPLE_TOTAL_BYTES,
                        total,
                    ));
                }
                let mut text = memory.string(bytes)?;
                let mut segments = Vec::new();
                for line in &lines[start..index] {
                    let start = text.len();
                    text.push_str(line.full);
                    memory.push(
                        &mut segments,
                        Segment {
                            generated: start..text.len(),
                            original: line.original,
                        },
                    )?;
                }
                let origin = source
                    .span(current.comment.range().start..lines[index].end)
                    .expect("checked example range");
                let id = memory.text(id)?;
                memory.push(
                    &mut attachment.examples,
                    Example {
                        id,
                        mode,
                        text,
                        origin,
                        segments,
                    },
                )?;
                budget.examples += 1;
                budget.example_bytes = total;
                index += 1;
            }
            section if SECTIONS.contains(&section) => {
                let inapplicable = value == "inapplicable";
                if !(value.is_empty()
                    || inapplicable
                        && matches!(section, "authority" | "cancellation" | "interoperability"))
                {
                    return Err(fail(
                        source,
                        current.comment,
                        "Only authority, cancellation and interoperability permit inapplicable with a reason.",
                    ));
                }
                let end = prose_end(lines, index);
                let prose = prose(source, &lines[index..end], memory)?.ok_or_else(|| {
                    fail(
                        source,
                        current.comment,
                        "A contract section requires nonempty prose or an inapplicability reason.",
                    )
                })?;
                memory.map_entry::<String, Section>(attachment.sections.len())?;
                attachment.sections.insert(
                    memory.text(section)?,
                    if inapplicable {
                        Section::Inapplicable(prose)
                    } else {
                        Section::Documented(prose)
                    },
                );
                index = end;
            }
            _ => {
                return Err(fail(
                    source,
                    current.comment,
                    "This metadata directive is not defined by version 1.",
                ));
            }
        }
    }
    memory.release(Memory::map_storage::<&str, ()>(seen.len()));
    memory.release(Memory::map_storage::<&str, ()>(examples.len()));
    Ok(attachment)
}
