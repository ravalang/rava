use super::*;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};
#[derive(Clone, Debug)]
pub enum Part {
    Event(Value),
    Hole(Hole, Context),
    CodeStart,
    CodeEnd,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    Inline,
    Block,
    Code,
    CodeBlock,
}
fn record(name: &str, fields: Vec<Value>) -> Value {
    let mut v = vec![s(name)];
    v.extend(fields);
    a(v)
}
fn start(tag: Tag<'_>) -> Result<Value> {
    Ok(match tag {
        Tag::Paragraph => record("paragraph", vec![]),
        Tag::Heading { level, .. } => record("heading", vec![s((level as u8).to_string())]),
        Tag::BlockQuote(None) => record("blockquote", vec![]),
        Tag::CodeBlock(k) => record(
            "codeblock",
            vec![s(match k {
                CodeBlockKind::Indented => String::new(),
                CodeBlockKind::Fenced(i) => i.to_string(),
            })],
        ),
        Tag::List(n) => record(
            "list",
            vec![s(n.map(|n| n.to_string()).unwrap_or_default())],
        ),
        Tag::Item => record("item", vec![]),
        Tag::Emphasis => record("emphasis", vec![]),
        Tag::Strong => record("strong", vec![]),
        Tag::Link {
            dest_url, title, ..
        } => record("link", vec![s(dest_url.as_ref()), s(title.as_ref())]),
        Tag::Image {
            dest_url, title, ..
        } => record("image", vec![s(dest_url.as_ref()), s(title.as_ref())]),
        other => return Err(unsupported_tag(other.to_end())),
    })
}
fn end(tag: TagEnd) -> Result<&'static str> {
    Ok(match tag {
        TagEnd::Paragraph => "paragraph",
        TagEnd::Heading(_) => "heading",
        TagEnd::BlockQuote(None) => "blockquote",
        TagEnd::CodeBlock => "codeblock",
        TagEnd::List(_) => "list",
        TagEnd::Item => "item",
        TagEnd::Emphasis => "emphasis",
        TagEnd::Strong => "strong",
        TagEnd::Link => "link",
        TagEnd::Image => "image",
        other => return Err(unsupported_tag(other)),
    })
}
fn event(e: Event<'_>) -> Result<Value> {
    Ok(match e {
        Event::Start(t) => start(t)?,
        Event::End(t) => record("end", vec![s(end(t)?)]),
        Event::Text(t) => record("text", vec![s(t.as_ref())]),
        Event::Code(t) => record("code", vec![s(t.as_ref())]),
        Event::SoftBreak => record("softbreak", vec![]),
        Event::HardBreak => record("hardbreak", vec![]),
        Event::Rule => record("rule", vec![]),
        other => return Err(unsupported_event(&other)),
    })
}
fn unsupported_tag(tag: TagEnd) -> Error {
    let construct = match tag {
        TagEnd::HtmlBlock => "raw HTML",
        TagEnd::BlockQuote(Some(_)) => "an alert block",
        TagEnd::FootnoteDefinition => "a footnote",
        TagEnd::Table | TagEnd::TableHead | TagEnd::TableRow | TagEnd::TableCell => "a table",
        TagEnd::DefinitionList | TagEnd::DefinitionListTitle | TagEnd::DefinitionListDefinition => {
            "a definition list"
        }
        TagEnd::Strikethrough => "strikethrough",
        TagEnd::Superscript => "superscript",
        TagEnd::Subscript => "subscript",
        TagEnd::MetadataBlock(_) => "a metadata block",
        _ => "an unsupported Markdown block",
    };
    profile(
        construct,
        "Markdown content",
        vec!["paragraphs, headings, lists, quotations, code, emphasis, links or images".into()],
    )
}
fn unsupported_event(e: &Event<'_>) -> Error {
    let construct = match e {
        Event::Html(_) | Event::InlineHtml(_) => "raw HTML",
        Event::InlineMath(_) | Event::DisplayMath(_) => "math markup",
        Event::FootnoteReference(_) => "a footnote reference",
        Event::TaskListMarker(_) => "a task checkbox",
        Event::Start(t) => return unsupported_tag(t.to_end()),
        Event::End(t) => return unsupported_tag(*t),
        _ => "an unsupported Markdown event",
    };
    profile(
        construct,
        "Markdown content",
        vec!["ordinary Markdown text or a code block".into()],
    )
}
pub fn parse(source: &str) -> Result<Value> {
    if source.len() > MAX_INPUT {
        return Err(budget("input bytes", Some(MAX_INPUT), Some(source.len())));
    }
    let mut events = vec![];
    let mut depth = 0;
    for (e, r) in Parser::new_ext(source, Options::empty()).into_offset_iter() {
        if matches!(e, Event::Start(_)) {
            depth += 1;
        }
        if depth > MAX_DEPTH {
            return Err(budget("nesting depth", Some(MAX_DEPTH), Some(depth)).at(r));
        }
        if events.len() >= MAX_NODES {
            return Err(budget("events", Some(MAX_NODES), Some(events.len() + 1)).at(r));
        }
        if matches!(e, Event::End(_)) {
            depth -= 1;
        }
        events.push(event(e).map_err(|mut e| {
            e.range = r;
            e
        })?);
    }
    let result = a(events);
    normalize(&result)
}
pub fn template(source: &str) -> Result<Vec<Part>> {
    if source.len() > MAX_INPUT {
        return Err(budget("input bytes", Some(MAX_INPUT), Some(source.len())));
    }
    // A marker is chosen outside both source bytes and every decoded parser event.
    // The offset map then requires each occurrence to originate in its actual hole.
    let mut original = Vec::new();
    for event in Parser::new_ext(source, Options::empty()).into_offset_iter() {
        if original.len() >= MAX_NODES {
            return Err(budget("events", Some(MAX_NODES), Some(original.len() + 1)).at(event.1));
        }
        original.push(event);
    }
    fn contains(v: &Value, needle: &str) -> bool {
        match v {
            Value::String(s) => s.contains(needle),
            Value::Array(v) => v.iter().any(|v| contains(v, needle)),
            _ => false,
        }
    }
    let mut nonce = 0;
    let marker = loop {
        let m = format!("\u{e000}rava{nonce}z");
        if !source.contains(&m)
            && !original
                .iter()
                .any(|(e, _)| event(e.clone()).ok().is_some_and(|v| contains(&v, &m)))
        {
            break m;
        }
        nonce += 1;
    };
    let mut adapted = String::new();
    let mut holes = vec![];
    let mut i = 0;
    let mut offsets = vec![];
    while i < source.len() {
        if source[i..].starts_with("$$") {
            offsets.push(i);
            adapted.push('$');
            i += 2;
        } else if source[i..].starts_with("${") {
            let h = hole(source, i)?;
            let token = format!("{marker}{}\u{e001}", holes.len());
            let at = adapted.len();
            offsets.extend(std::iter::repeat_n(i, token.len()));
            adapted.push_str(&token);
            i = h.range.end;
            let line_start = source[..h.range.start].rfind('\n').map_or(0, |n| n + 1);
            let line_end = source[h.range.end..]
                .find('\n')
                .map_or(source.len(), |n| n + h.range.end);
            let block = source[line_start..line_end].trim() == &source[h.range.clone()];
            holes.push((h, token, at..adapted.len(), block, false));
        } else {
            let c = source[i..].chars().next().unwrap();
            offsets.extend(i..i + c.len_utf8());
            adapted.push(c);
            i += c.len_utf8();
        }
    }
    offsets.push(source.len());
    let mut out = vec![];
    let mut codeblock = false;
    for (e, range) in Parser::new_ext(&adapted, Options::empty()).into_offset_iter() {
        if matches!(e, Event::Start(Tag::CodeBlock(_))) {
            codeblock = true;
        }
        if matches!(e, Event::End(TagEnd::CodeBlock)) {
            codeblock = false;
        }
        let code = matches!(&e, Event::Code(_));
        match e {
            Event::Text(t) | Event::Code(t) => {
                if code {
                    out.push(Part::CodeStart);
                }
                let mut rest = t.as_ref();
                let mut parts = vec![];
                while let Some(at) = rest.find(&marker) {
                    if at > 0 {
                        parts.push(Part::Event(record(
                            if code { "code" } else { "text" },
                            vec![s(&rest[..at])],
                        )));
                    }
                    let Some(index) = holes.iter().position(|(_, token, origin, _, used)| {
                        !used
                            && rest[at..].starts_with(token)
                            && range.start <= origin.start
                            && range.end >= origin.end
                    }) else {
                        return Err(data_error(
                            "an insertion marker mapped to its original source",
                        )
                        .at(offsets[range.start]..offsets[range.end]));
                    };
                    let (h, token, _, block, used) = &mut holes[index];
                    *used = true;
                    parts.push(Part::Hole(
                        h.clone(),
                        if codeblock {
                            Context::CodeBlock
                        } else if code {
                            Context::Code
                        } else if *block {
                            Context::Block
                        } else {
                            Context::Inline
                        },
                    ));
                    rest = &rest[at + token.len()..];
                }
                if !rest.is_empty() {
                    parts.push(Part::Event(record(
                        if code { "code" } else { "text" },
                        vec![s(rest)],
                    )));
                }
                out.extend(parts);
                if code {
                    out.push(Part::CodeEnd);
                }
            }
            e => out.push(Part::Event(event(e).map_err(|mut e| {
                e.range = offsets[range.start]..offsets[range.end];
                e
            })?)),
        }
    }
    for (h, _, _, _, used) in holes {
        if !used {
            let mut e = profile(
                "an insertion",
                "Markdown link, title or structural syntax",
                vec!["an insertion in text, code or a whole block".into()],
            );
            e.range = h.range;
            return Err(e);
        }
    }
    // A block hole replaces its enclosing paragraph, rather than nesting blocks.
    let mut i = 0;
    while i < out.len() {
        if i > 0
            && i + 1 < out.len()
            && matches!(&out[i], Part::Hole(_, Context::Inline))
            && matches!(&out[i-1],Part::Event(v) if *v==record("paragraph",vec![]))
            && matches!(&out[i+1],Part::Event(v) if *v==record("end",vec![s("paragraph")]))
            && let Part::Hole(_, context) = &mut out[i]
        {
            *context = Context::Block;
        }
        if matches!(&out[i], Part::Hole(_, Context::Block)) {
            if (i == 0
                || i + 1 >= out.len()
                || !matches!(&out[i-1],Part::Event(v) if *v==record("paragraph",vec![]))
                || !matches!(&out[i+1],Part::Event(v) if *v==record("end",vec![s("paragraph")])))
                && let Part::Hole(h, _) = &out[i]
            {
                let mut e = profile(
                    "a block insertion mixed with other content",
                    "Markdown block",
                    vec!["an insertion on its own paragraph".into()],
                );
                e.range = h.range.clone();
                return Err(e);
            }
            out.remove(i + 1);
            out.remove(i - 1);
            i = i.saturating_sub(1);
        }
        i += 1;
    }
    Ok(out)
}
fn level(s: &str) -> Result<HeadingLevel> {
    Ok(match s {
        "1" => HeadingLevel::H1,
        "2" => HeadingLevel::H2,
        "3" => HeadingLevel::H3,
        "4" => HeadingLevel::H4,
        "5" => HeadingLevel::H5,
        "6" => HeadingLevel::H6,
        _ => return Err(data_error("a heading level from 1 through 6")),
    })
}
fn tag(v: &[Value]) -> Result<Tag<'static>> {
    let name = string(
        v.first()
            .ok_or_else(|| data_error("a Markdown record beginning with its tag"))?,
    )?;
    let expected = match name {
        "heading" | "codeblock" | "list" => 2,
        "link" | "image" => 3,
        _ => 1,
    };
    if v.len() != expected {
        return Err(data_error(
            "the declared number of fields for this Markdown tag",
        ));
    }
    Ok(match name {
        "paragraph" => Tag::Paragraph,
        "heading" => Tag::Heading {
            level: level(string(&v[1])?)?,
            id: None,
            classes: vec![],
            attrs: vec![],
        },
        "blockquote" => Tag::BlockQuote(None),
        "codeblock" => Tag::CodeBlock(CodeBlockKind::Fenced(string(&v[1])?.to_owned().into())),
        "list" => Tag::List(if string(&v[1])?.is_empty() {
            None
        } else {
            Some(
                string(&v[1])?
                    .parse()
                    .map_err(|_| data_error("an unsigned list start number"))?,
            )
        }),
        "item" => Tag::Item,
        "emphasis" => Tag::Emphasis,
        "strong" => Tag::Strong,
        "link" => Tag::Link {
            link_type: LinkType::Inline,
            dest_url: string(&v[1])?.to_owned().into(),
            title: string(&v[2])?.to_owned().into(),
            id: "".into(),
        },
        "image" => Tag::Image {
            link_type: LinkType::Inline,
            dest_url: string(&v[1])?.to_owned().into(),
            title: string(&v[2])?.to_owned().into(),
            id: "".into(),
        },
        _ => return Err(data_error("a supported Markdown tag")),
    })
}
pub fn events(value: &Value) -> Result<Vec<Event<'static>>> {
    let mut stack = vec![];
    let mut result = vec![];
    let mut b = Budget::default();
    for value in array(value)? {
        b.node(stack.len())?;
        let v = array(value)?;
        let name = string(
            v.first()
                .ok_or_else(|| data_error("a Markdown record beginning with its tag"))?,
        )?;
        for field in v {
            b.text(string(field)?)?;
            if string(field)?.contains('\0') {
                return Err(profile(
                    "a NUL character",
                    "Markdown text",
                    vec!["text without NUL".into()],
                ));
            }
        }
        let parent = stack
            .last()
            .map(|(name, _): &(String, TagEnd)| name.as_str());
        if name != "end" {
            let inline = matches!(
                name,
                "text"
                    | "code"
                    | "softbreak"
                    | "hardbreak"
                    | "emphasis"
                    | "strong"
                    | "link"
                    | "image"
            );
            let valid = match parent {
                None => matches!(
                    name,
                    "paragraph" | "heading" | "blockquote" | "codeblock" | "list" | "rule"
                ),
                Some("list") => name == "item",
                Some("codeblock") => name == "text",
                Some("paragraph" | "heading" | "emphasis" | "strong" | "link" | "image") => inline,
                Some("item") => name != "item",
                Some("blockquote") => !inline && name != "item",
                _ => false,
            };
            if !valid || name == "link" && stack.iter().any(|(n, _)| n == "link") {
                return Err(data_error(
                    "a Markdown child allowed by its parent, without nested links",
                ));
            }
        }
        let e = match name {
            "text" | "code" if v.len() == 2 => {
                if name == "text" {
                    Event::Text(string(&v[1])?.to_owned().into())
                } else {
                    Event::Code(string(&v[1])?.to_owned().into())
                }
            }
            "softbreak" if v.len() == 1 => Event::SoftBreak,
            "hardbreak" if v.len() == 1 => Event::HardBreak,
            "rule" if v.len() == 1 => Event::Rule,
            "end" if v.len() == 2 => {
                let (n, t) = stack
                    .pop()
                    .ok_or_else(|| data_error("an opening Markdown event before its end"))?;
                if n != string(&v[1])? {
                    return Err(data_error(
                        "a closing Markdown event matching its opening tag",
                    ));
                }
                Event::End(t)
            }
            _ => {
                let tag = tag(v)?;
                if stack.last().is_some_and(|(name, _)| name == "codeblock") {
                    return Err(data_error("only text inside a code block"));
                }
                stack.push((name.to_owned(), tag.to_end()));
                Event::Start(tag)
            }
        };
        result.push(e);
    }
    if !stack.is_empty() {
        return Err(data_error("a closing event for each open Markdown block"));
    }
    Ok(result)
}
pub fn validate(value: &Value) -> Result<()> {
    events(value).map(|_| ())
}
pub fn render(value: &Value) -> Result<String> {
    fn encoded(text: &str) -> Result<String> {
        let mut out = String::new();
        for c in text.chars() {
            append(&mut out, &format!("&#{};", c as u32))?;
        }
        Ok(out)
    }
    let mut safe = vec![];
    let mut code = false;
    let original = events(value)?;
    for (position, e) in original.iter().cloned().enumerate() {
        match e {
            Event::Start(Tag::CodeBlock(kind)) => {
                code = true;
                let info = match kind {
                    CodeBlockKind::Fenced(info) => encoded(&info)?,
                    CodeBlockKind::Indented => String::new(),
                };
                safe.push(Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(
                    info.into(),
                ))));
            }
            Event::Start(Tag::Link {
                dest_url, title, ..
            }) => safe.push(Event::Start(Tag::Link {
                link_type: LinkType::Inline,
                dest_url: encoded(&dest_url)?.into(),
                title: encoded(&title)?.into(),
                id: "".into(),
            })),
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => safe.push(Event::Start(Tag::Image {
                link_type: LinkType::Inline,
                dest_url: encoded(&dest_url)?.into(),
                title: encoded(&title)?.into(),
                id: "".into(),
            })),
            Event::End(TagEnd::CodeBlock) => {
                code = false;
                safe.push(e);
            }
            Event::SoftBreak => safe.push(Event::InlineHtml("&#10;".into())),
            Event::Text(t) if !code => {
                let mut escaped = String::new();
                for (i, c) in t.char_indices() {
                    let adjacent = c == ' '
                        && (i == 0
                            && original.get(position.wrapping_sub(1)).is_some_and(|e| {
                                matches!(e, Event::End(TagEnd::Emphasis | TagEnd::Strong))
                            })
                            || i + c.len_utf8() == t.len()
                                && original.get(position + 1).is_some_and(|e| {
                                    matches!(e, Event::Start(Tag::Emphasis | Tag::Strong))
                                }));
                    if c.is_alphanumeric() || !c.is_ascii() || adjacent {
                        append(&mut escaped, c.encode_utf8(&mut [0; 4]))?;
                    } else {
                        append(&mut escaped, &format!("&#{};", c as u32))?;
                    }
                }
                safe.push(Event::InlineHtml(escaped.into()));
            }
            e => safe.push(e),
        }
    }
    struct Writer {
        text: String,
        error: Option<Error>,
    }
    impl std::fmt::Write for Writer {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            append(&mut self.text, s).map_err(|e| {
                self.error = Some(e);
                std::fmt::Error
            })
        }
    }
    let mut out = Writer {
        text: String::new(),
        error: None,
    };
    let fence = pulldown_cmark_to_cmark::calculate_code_block_token_count(safe.iter())
        .unwrap_or(3)
        .max(3);
    let mut state = None;
    let mut lists = vec![];
    let mut emphasis = vec![];
    let mut counts = vec![0usize; MAX_DEPTH + 1];
    for (position, event) in safe.iter().enumerate() {
        if matches!(event, Event::Start(Tag::List(_))) {
            let depth = lists.len();
            counts[depth] += 1;
            let mut nesting = 0;
            let mut loose = false;
            for next in &safe[position + 1..] {
                match next {
                    Event::Start(Tag::Paragraph) if nesting == 1 => {
                        loose = true;
                        nesting += 1;
                    }
                    Event::Start(_) => nesting += 1,
                    Event::End(TagEnd::List(_)) if nesting == 0 => break,
                    Event::End(_) => nesting -= 1,
                    _ => {}
                }
            }
            lists.push((counts[depth] % 2, !loose));
        }
        if matches!(event, Event::Start(Tag::Emphasis | Tag::Strong)) {
            let marker = if matches!(event, Event::Start(Tag::Emphasis))
                && position > 0
                && matches!(&safe[position - 1], Event::Start(Tag::Emphasis))
            {
                1 - emphasis.last().copied().unwrap_or(0)
            } else {
                0
            };
            emphasis.push(marker);
        }
        let marker = emphasis.last().copied().unwrap_or(0);
        let current = lists.last().map_or(0, |p| p.0);
        let mut options = pulldown_cmark_to_cmark::Options {
            emphasis_token: if marker == 0 { '*' } else { '_' },
            strong_token: if marker == 0 { "**" } else { "__" },
            code_block_token_count: fence,
            list_token: if current == 0 { '-' } else { '*' },
            ordered_list_token: if current == 0 { ')' } else { '.' },
            ..Default::default()
        };
        if lists.last().is_some_and(|(_, tight)| *tight) {
            options.newlines_after_headline = 1;
            options.newlines_after_codeblock = 1;
            options.newlines_after_blockquote = 1;
        }
        if lists.len() > 1 {
            options.newlines_after_list = 1;
        }
        state = Some(
            pulldown_cmark_to_cmark::cmark_resume_with_options(
                std::iter::once(event),
                &mut out,
                state,
                options,
            )
            .map_err(|_| out.error.take().unwrap_or_else(limit))?,
        );
        if matches!(
            event,
            Event::End(TagEnd::BlockQuote(_) | TagEnd::CodeBlock | TagEnd::Heading(_))
        ) && lists.last().is_some_and(|(_, tight)| *tight)
        {
            state.as_mut().unwrap().newlines_before_start = 1;
        }
        if matches!(event, Event::End(TagEnd::Emphasis | TagEnd::Strong)) {
            emphasis.pop();
        }
        if matches!(event, Event::End(TagEnd::Item))
            && let Some((_, tight)) = lists.last()
        {
            state.as_mut().unwrap().newlines_before_start = if *tight { 1 } else { 2 };
        }
        if matches!(event, Event::End(TagEnd::List(_))) {
            lists.pop();
            state.as_mut().unwrap().newlines_before_start =
                if lists.last().is_some_and(|(_, tight)| *tight) {
                    1
                } else {
                    2
                };
        }
    }
    if let Some(state) = state {
        state
            .finalize(&mut out)
            .map_err(|_| out.error.take().unwrap_or_else(limit))?;
    }
    Ok(out.text)
}
pub fn to_html(value: &Value, prefix: Option<&str>) -> Result<Vec<html::Node>> {
    to_html_with_limit(value, prefix, 4096)
}
pub fn to_html_with_limit(
    value: &Value,
    prefix: Option<&str>,
    maximum: usize,
) -> Result<Vec<html::Node>> {
    use html::{Attribute, AttributeValue, Node};
    fn el(name: &str, attributes: Vec<Attribute>, children: Vec<Node>) -> Node {
        Node::Element {
            name: name.into(),
            attributes,
            children,
            range: 0..0,
            closing: None,
        }
    }
    fn attr(name: &str, text: String) -> Attribute {
        Attribute {
            name: name.into(),
            value: AttributeValue::Text(text),
            range: 0..0,
        }
    }
    let mut stack: Vec<(Tag<'static>, Vec<Node>)> = vec![];
    let mut root = vec![];
    for event in events(value)? {
        let hardbreak = matches!(&event, Event::HardBreak);
        let node = match event {
            Event::Start(tag) => {
                stack.push((tag, vec![]));
                continue;
            }
            Event::End(_) => {
                let (tag, children) = stack
                    .pop()
                    .ok_or_else(|| data_error("an opening Markdown event before its end"))?;
                match tag {
                    Tag::Paragraph => el("p", vec![], children),
                    Tag::Heading { level, .. } => {
                        el(&format!("h{}", level as u8), vec![], children)
                    }
                    Tag::BlockQuote(_) => el("blockquote", vec![], children),
                    Tag::CodeBlock(kind) => {
                        let mut attrs = vec![];
                        if let CodeBlockKind::Fenced(info) = kind
                            && let Some(language) = info.split_whitespace().next()
                        {
                            attrs.push(attr("class", format!("language-{language}")));
                        }
                        el("pre", vec![], vec![el("code", attrs, children)])
                    }
                    Tag::List(start) => el(
                        if start.is_some() { "ol" } else { "ul" },
                        start
                            .filter(|n| *n != 1)
                            .map(|n| vec![attr("start", n.to_string())])
                            .unwrap_or_default(),
                        children,
                    ),
                    Tag::Item => el("li", vec![], children),
                    Tag::Emphasis => el("em", vec![], children),
                    Tag::Strong => el("strong", vec![], children),
                    Tag::Link {
                        dest_url, title, ..
                    } => {
                        let mut attrs = vec![Attribute {
                            name: "href".into(),
                            value: AttributeValue::Url(url(&dest_url, prefix, maximum)?),
                            range: 0..0,
                        }];
                        if !title.is_empty() {
                            attrs.push(attr("title", title.to_string()));
                        }
                        el("a", attrs, children)
                    }
                    Tag::Image {
                        dest_url, title, ..
                    } => {
                        fn text(nodes: &[Node], out: &mut String) {
                            for n in nodes {
                                match n {
                                    Node::Text(t) => out.push_str(t),
                                    Node::Element { children, .. } => text(children, out),
                                    _ => {}
                                }
                            }
                        }
                        let mut alt = String::new();
                        text(&children, &mut alt);
                        let mut attrs = vec![
                            Attribute {
                                name: "src".into(),
                                value: AttributeValue::Url(url(&dest_url, prefix, maximum)?),
                                range: 0..0,
                            },
                            attr("alt", alt),
                        ];
                        if !title.is_empty() {
                            attrs.push(attr("title", title.to_string()));
                        }
                        el("img", attrs, vec![])
                    }
                    other => return Err(unsupported_tag(other.to_end())),
                }
            }
            Event::Text(t) => Node::Text(t.to_string()),
            Event::Code(t) => el("code", vec![], vec![Node::Text(t.to_string())]),
            Event::SoftBreak => Node::Text("\n".into()),
            Event::HardBreak => el("br", vec![], vec![]),
            Event::Rule => el("hr", vec![], vec![]),
            other => return Err(unsupported_event(&other)),
        };
        if let Some((_, children)) = stack.last_mut() {
            children.push(node);
        } else {
            root.push(node);
        }
        if hardbreak {
            let newline = Node::Text("\n".into());
            if let Some((_, children)) = stack.last_mut() {
                children.push(newline);
            } else {
                root.push(newline);
            }
        }
    }
    html::validate(&root, false)?;
    Ok(root)
}

pub fn normalize(value: &Value) -> Result<Value> {
    validate(value)?;
    let mut out: Vec<Value> = vec![];
    for v in array(value)? {
        let mut v = v.clone();
        if v == record("softbreak", vec![]) {
            v = record("text", vec![s("\n")]);
        }
        if let Value::Array(fields) = &mut v
            && fields.first() == Some(&s("code"))
            && let Value::String(text) = &mut fields[1]
        {
            *text = text.replace("\r\n", " ").replace(['\r', '\n'], " ");
        }
        if v == record("end", vec![s("codeblock")])
            && let Some(Value::Array(fields)) = out.last_mut()
            && fields.first() == Some(&s("text"))
            && let Value::String(text) = &mut fields[1]
            && !text.ends_with('\n')
        {
            text.push('\n');
        }
        let fields = array(&v)?;
        if string(&fields[0])? == "text" {
            let text = string(&fields[1])?;
            if text.is_empty() {
                continue;
            }
            if let Some(Value::Array(previous)) = out.last_mut()
                && previous.len() == 2
                && previous[0] == s("text")
                && let Value::String(t) = &mut previous[1]
            {
                t.push_str(text);
                continue;
            }
        }
        if matches!(fields, [Value::String(tag),Value::String(text)] if tag=="code" && text.is_empty())
        {
            continue;
        }
        if matches!(fields,[Value::String(tag),Value::String(name)] if tag=="end" && matches!(name.as_str(),"paragraph"|"emphasis"|"strong") && out.last()==Some(&record(name,vec![])))
        {
            out.pop();
            continue;
        }
        out.push(v.clone());
    }
    Ok(a(out))
}
