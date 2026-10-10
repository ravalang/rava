use super::*;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttributeValue {
    Text(String),
    Url(Url),
    Hole(Hole),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub value: AttributeValue,
    pub range: Range<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Text(String),
    Element {
        name: String,
        attributes: Vec<Attribute>,
        children: Vec<Node>,
        range: Range<usize>,
        closing: Option<Range<usize>>,
    },
    Hole(Hole),
}
pub fn allowed(name: &str) -> bool {
    "a abbr address article aside b bdi bdo blockquote br caption cite code col colgroup data dd del details dfn div dl dt em figcaption figure footer h1 h2 h3 h4 h5 h6 header hgroup hr i img input ins kbd label legend li main mark menu nav ol p picture pre q rp rt ruby s samp section small source span strong sub summary sup table tbody td th thead time tr u ul var wbr".split_whitespace().any(|n| n==name)
}
pub fn void(name: &str) -> bool {
    matches!(
        name,
        "br" | "col" | "hr" | "img" | "input" | "source" | "wbr"
    )
}
pub fn url_attribute(tag: &str, name: &str) -> bool {
    matches!(
        (tag, name),
        ("a", "href")
            | ("img" | "input" | "source", "src")
            | ("blockquote" | "q" | "del" | "ins", "cite")
    )
}
pub fn attribute(tag: &str, name: &str) -> bool {
    if url_attribute(tag, name)
        || matches!(name, "id" | "class" | "title" | "lang" | "dir" | "role")
    {
        return true;
    }
    if let Some(suffix) = name
        .strip_prefix("aria-")
        .or_else(|| name.strip_prefix("data-"))
    {
        return !suffix.is_empty()
            && suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    }
    match tag {
        "img" => matches!(name, "alt" | "width" | "height" | "loading" | "decoding"),
        "input" => matches!(
            name,
            "type"
                | "value"
                | "name"
                | "disabled"
                | "checked"
                | "readonly"
                | "required"
                | "multiple"
                | "placeholder"
                | "min"
                | "max"
                | "step"
        ),
        "td" => matches!(name, "colspan" | "rowspan" | "headers"),
        "th" => matches!(name, "colspan" | "rowspan" | "headers" | "scope" | "abbr"),
        "ol" => matches!(name, "start" | "reversed" | "type"),
        "li" | "data" => name == "value",
        "time" | "del" | "ins" => name == "datetime",
        "details" => name == "open",
        "label" => name == "for",
        "source" => matches!(name, "type" | "media" | "width" | "height"),
        "col" | "colgroup" => name == "span",
        "a" => matches!(name, "hreflang" | "type"),
        _ => false,
    }
}
pub fn scalar(c: char) -> bool {
    c != '\0' && (!c.is_control() || matches!(c, '\n' | '\r' | '\t'))
}
pub fn entities(text: &str) -> Result<String> {
    decode_text(text, false)
}
fn decode_text(text: &str, template: bool) -> Result<String> {
    let mut out = String::new();
    let mut at = 0;
    while at < text.len() {
        let c = text[at..].chars().next().unwrap();
        if template && text[at..].starts_with("$$") {
            out.push('$');
            at += 2;
            continue;
        }
        if template && text[at..].starts_with("${") {
            return Err(syntax(
                "an insertion occupying the complete attribute value",
                Some("an insertion mixed with text".into()),
            )
            .at(at..at + 2));
        }
        if c != '&' {
            if !scalar(c) {
                return Err(syntax(
                    "a printable Unicode character, tab or line ending",
                    Some(format!("U+{:04X}", c as u32)),
                )
                .at(at..at + c.len_utf8()));
            }
            if c == '\r' {
                out.push('\n');
                at += if text[at..].starts_with("\r\n") { 2 } else { 1 };
            } else {
                out.push(c);
                at += c.len_utf8();
            }
            continue;
        }
        let end = text[at..]
            .find(';')
            .map(|n| n + at)
            .ok_or_else(|| syntax("`;` after the character reference", None).at(at..text.len()))?;
        let invalid = || {
            syntax(
                "a named character reference or a numeric Unicode scalar",
                Some(text[at..=end].into()),
            )
            .at(at..end + 1)
        };
        if end - at > 40 {
            return Err(invalid());
        }
        let entity = &text[at + 1..end];
        if let Some(n) = entity.strip_prefix('#') {
            let n = if let Some(n) = n.strip_prefix('x').or_else(|| n.strip_prefix('X')) {
                u32::from_str_radix(n, 16)
            } else {
                n.parse()
            }
            .map_err(|_| invalid())?;
            let c = char::from_u32(n).ok_or_else(invalid)?;
            let c = if (128..160).contains(&n) {
                web_atoms::C1_REPLACEMENTS[(n - 128) as usize].unwrap_or(c)
            } else {
                c
            };
            if !scalar(c) {
                return Err(invalid());
            }
            out.push(c);
        } else {
            let key = &text[at + 1..=end];
            let &(first, second) = web_atoms::NAMED_ENTITIES.get(key).ok_or_else(invalid)?;
            out.push(char::from_u32(first).ok_or_else(invalid)?);
            if second != 0 {
                out.push(char::from_u32(second).ok_or_else(invalid)?);
            }
        }
        at = end + 1;
    }
    Ok(out)
}
pub fn parse(source: &str, template: bool, jsx: bool, prefix: Option<&str>) -> Result<Vec<Node>> {
    parse_with_limit(source, template, jsx, prefix, 4096)
}
pub fn parse_with_limit(
    source: &str,
    template: bool,
    jsx: bool,
    prefix: Option<&str>,
    maximum: usize,
) -> Result<Vec<Node>> {
    if source.len() > MAX_INPUT {
        return Err(budget("input bytes", Some(MAX_INPUT), Some(source.len())));
    }
    let mut p = Parser {
        source,
        at: 0,
        template,
        jsx,
        prefix,
        maximum,
        budget: Budget::default(),
    };
    let mut nodes = p.nodes(None, 0)?;
    if jsx {
        normalize_jsx_layout(&mut nodes, false);
    }
    validate(&nodes, template || jsx)?;
    Ok(nodes)
}

fn normalize_jsx_layout(nodes: &mut Vec<Node>, in_pre: bool) {
    let structural = nodes
        .iter()
        .any(|node| matches!(node, Node::Element { .. } | Node::Hole(_)));
    nodes.retain_mut(|node| match node {
        Node::Text(text)
            if !in_pre && structural && text.contains(['\n', '\r']) && text.trim().is_empty() =>
        {
            false
        }
        Node::Element { name, children, .. } => {
            normalize_jsx_layout(children, in_pre || name == "pre");
            true
        }
        _ => true,
    });
}
struct Parser<'a> {
    source: &'a str,
    at: usize,
    template: bool,
    jsx: bool,
    prefix: Option<&'a str>,
    maximum: usize,
    budget: Budget,
}
struct OpenElement {
    name: String,
    attributes: Vec<Attribute>,
    opener: Range<usize>,
    short: bool,
}
struct Closing<'a> {
    name: &'a str,
    opener: Range<usize>,
    span: &'a mut Option<Range<usize>>,
}
impl Parser<'_> {
    fn expected(&self, expected: impl Into<String>) -> Error {
        let found = self.source[self.at..].chars().next();
        syntax(expected, found.map(|c| c.to_string()))
            .at(self.at..found.map_or(self.at, |c| self.at + c.len_utf8()))
    }
    fn name(&mut self) -> Result<String> {
        let start = self.at;
        while self.at < self.source.len()
            && (self.source.as_bytes()[self.at].is_ascii_alphanumeric()
                || matches!(self.source.as_bytes()[self.at], b'-' | b'_' | b'.'))
        {
            self.at += 1;
        }
        if self.at == start || !self.source.as_bytes()[start].is_ascii_alphabetic() {
            return Err(self.expected("a tag or attribute name beginning with a letter"));
        }
        Ok(self.source[start..self.at].into())
    }
    fn space(&mut self) {
        while self.at < self.source.len() && self.source.as_bytes()[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }
    fn open_element(&mut self) -> Result<OpenElement> {
        let start = self.at;
        self.at += 1;
        let raw = if self.jsx && self.source[self.at..].starts_with('>') {
            String::new()
        } else {
            self.name()?
        };
        let component = self.jsx && (raw.is_empty() || raw.as_bytes()[0].is_ascii_uppercase());
        if component
            && !raw.is_empty()
            && !raw.split('.').all(|part| {
                part.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
                    && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        {
            return Err(syntax(
                "capitalized component and module names separated by dots",
                Some(raw),
            )
            .at(start + 1..self.at));
        }
        let name = if component {
            raw
        } else {
            raw.to_ascii_lowercase()
        };
        let opener = start..self.at;
        if !component && !allowed(&name) {
            return Err(profile(
                format!("<{name}>"),
                "HTML tag",
                vec!["a supported structural HTML tag".into()],
            )
            .at(start + 1..self.at));
        }
        let mut attrs = vec![];
        let mut names = std::collections::HashMap::new();
        loop {
            let before = self.at;
            self.space();
            if self.source[self.at..].starts_with('>') || self.source[self.at..].starts_with("/>") {
                break;
            }
            if self.at == before {
                return Err(self.expected("whitespace before an attribute, `>` or `/>`"));
            }
            let astart = self.at;
            let mut attr = self.name()?;
            if !component {
                attr.make_ascii_lowercase();
            }
            if let Some(previous) = names.insert(attr.clone(), astart..self.at)
                && !component
            {
                return Err(Error {
                    issue: Issue::MalformedSyntax,
                    range: astart..self.at,
                    message: "duplicate HTML attribute",
                    evidence: Evidence::DuplicateAttribute {
                        name: attr,
                        previous,
                    },
                });
            }
            if attrs.len() >= 256 {
                return Err(
                    budget("attributes per element", Some(256), Some(attrs.len() + 1))
                        .at(astart..self.at),
                );
            }
            if !component && !attribute(&name, &attr) {
                return Err(profile(
                    attr,
                    format!("attribute of <{name}>"),
                    allowed_attributes(&name),
                )
                .at(astart..self.at));
            }
            self.space();
            if !self.source[self.at..].starts_with('=') {
                return Err(self.expected("`=` between the attribute name and value"));
            }
            self.at += 1;
            self.space();
            let quote = *self
                .source
                .as_bytes()
                .get(self.at)
                .ok_or_else(|| self.expected("a quoted attribute value"))?;
            if !matches!(quote, b'\'' | b'"') {
                return Err(self.expected("a single- or double-quoted attribute value"));
            }
            let quote_at = self.at;
            self.at += 1;
            let vstart = self.at;
            let len = self.source[self.at..].find(quote as char).ok_or_else(|| {
                syntax(
                    format!("`{}` to close the attribute value", quote as char),
                    None,
                )
                .at(self.source.len()..self.source.len())
                .opened(quote_at..quote_at + 1)
            })?;
            self.at += len;
            let raw = &self.source[vstart..self.at];
            let value = if self.template && raw.starts_with("${") {
                let h = hole(self.source, vstart)?;
                if h.range.end != self.at {
                    return Err(syntax(
                        "an insertion occupying the complete attribute value",
                        Some(raw.into()),
                    )
                    .at(vstart..self.at));
                }
                AttributeValue::Hole(h)
            } else {
                let text = decode_text(raw, self.template).map_err(|e| e.shifted(vstart))?;
                if !component && url_attribute(&name, &attr) {
                    // Entity decoding changes byte widths; retain the original quoted value's range.
                    AttributeValue::Url(
                        url(&text, self.prefix, self.maximum).map_err(|e| e.at(vstart..self.at))?,
                    )
                } else {
                    AttributeValue::Text(text)
                }
            };
            self.at += 1;
            attrs.push(Attribute {
                name: attr,
                value,
                range: astart..self.at,
            });
        }
        let short = self.source[self.at..].starts_with("/>");
        self.at += if short { 2 } else { 1 };
        Ok(OpenElement {
            name,
            attributes: attrs,
            opener,
            short,
        })
    }
    fn nodes(&mut self, close: Option<Closing<'_>>, depth: usize) -> Result<Vec<Node>> {
        if depth > MAX_DEPTH {
            return Err(budget("nesting depth", Some(MAX_DEPTH), Some(depth)).at(self.at..self.at));
        }
        let mut out = vec![];
        while self.at < self.source.len() {
            let start = self.at;
            if self.source[self.at..].starts_with("</") {
                self.at += 2;
                let name = if self.jsx && self.source[self.at..].starts_with('>') {
                    String::new()
                } else {
                    self.name()?
                };
                self.space();
                if !self.source[self.at..].starts_with('>') {
                    return Err(self.expected("`>` to finish the closing tag"));
                }
                let matches = close.as_ref().is_some_and(|close| {
                    close.name
                        == (if self.jsx {
                            name.as_str()
                        } else {
                            self.source[start + 2..self.at].trim()
                        })
                        || close.name == name.to_ascii_lowercase()
                });
                if !matches {
                    return Err(Error {
                        issue: Issue::MalformedSyntax,
                        range: start..self.at + 1,
                        message: "mismatched closing tag",
                        evidence: Evidence::ClosingTag {
                            expected: close.as_ref().map(|c| c.name.into()),
                            found: Some(name),
                            opener: close.as_ref().map(|c| c.opener.clone()),
                        },
                    });
                }
                if let Some(close) = close {
                    *close.span = Some(start + 2..start + 2 + name.len());
                }
                self.at += 1;
                return Ok(out);
            }
            if self.source[self.at..].starts_with("<!--") {
                let end = self.source[self.at + 4..].find("-->").ok_or_else(|| {
                    syntax("`-->` to close the comment", None)
                        .at(self.source.len()..self.source.len())
                        .opened(start..start + 4)
                })?;
                if self.source[self.at + 4..self.at + 4 + end].contains("--") {
                    return Err(syntax("comment text without `--`", Some("--".into()))
                        .at(start..self.at + end + 7));
                }
                self.at += end + 7;
                continue;
            }
            self.budget.node(depth).map_err(|e| e.at(start..start))?;
            if self.template && self.source[self.at..].starts_with("${") {
                let h = hole(self.source, self.at)?;
                self.at = h.range.end;
                out.push(Node::Hole(h));
                continue;
            }
            if self.source[self.at..].starts_with('<') {
                let OpenElement {
                    name,
                    attributes: attrs,
                    opener,
                    short,
                } = self.open_element()?;
                let mut closing = None;
                let mut children = if short || void(&name) {
                    vec![]
                } else {
                    self.nodes(
                        Some(Closing {
                            name: &name,
                            opener,
                            span: &mut closing,
                        }),
                        depth + 1,
                    )?
                };
                if name == "pre"
                    && let Some(Node::Text(t)) = children.first_mut()
                    && t.starts_with('\n')
                {
                    t.remove(0);
                }
                out.push(Node::Element {
                    name,
                    attributes: attrs,
                    children,
                    range: start..self.at,
                    closing,
                });
            } else {
                while self.at < self.source.len()
                    && !self.source[self.at..].starts_with('<')
                    && !(self.template && self.source[self.at..].starts_with("${"))
                {
                    if self.template && self.source[self.at..].starts_with("$$") {
                        self.at += 2;
                    } else {
                        self.at += self.source[self.at..].chars().next().unwrap().len_utf8();
                    }
                }
                out.push(Node::Text(
                    decode_text(&self.source[start..self.at], self.template)
                        .map_err(|e| e.shifted(start))?,
                ));
            }
        }
        if let Some(close) = close {
            Err(Error {
                issue: Issue::MalformedSyntax,
                range: self.at..self.at,
                message: "missing closing tag",
                evidence: Evidence::ClosingTag {
                    expected: Some(close.name.into()),
                    found: None,
                    opener: Some(close.opener),
                },
            })
        } else {
            Ok(out)
        }
    }
}
pub fn allowed_attributes(tag: &str) -> Vec<String> {
    "id class title lang dir role href src cite alt width height loading decoding type value name disabled checked readonly required multiple placeholder min max step colspan rowspan headers scope abbr start reversed datetime open for media span hreflang".split_whitespace()
        .filter(|a| attribute(tag, a)).map(str::to_owned).chain(["aria-*".into(), "data-*".into()]).collect()
}
fn phrasing(name: &str) -> bool {
    matches!(
        name,
        "a" | "abbr"
            | "b"
            | "bdi"
            | "bdo"
            | "br"
            | "cite"
            | "code"
            | "data"
            | "del"
            | "dfn"
            | "em"
            | "i"
            | "img"
            | "input"
            | "ins"
            | "kbd"
            | "label"
            | "mark"
            | "q"
            | "ruby"
            | "rp"
            | "rt"
            | "s"
            | "samp"
            | "small"
            | "span"
            | "strong"
            | "sub"
            | "sup"
            | "time"
            | "u"
            | "var"
            | "wbr"
    )
}
pub fn validate(nodes: &[Node], template: bool) -> Result<()> {
    fn walk(
        nodes: &[Node],
        ancestors: &mut Vec<(String, Range<usize>)>,
        b: &mut Budget,
        template: bool,
    ) -> Result<()> {
        for n in nodes {
            b.node(ancestors.len())?;
            match n {
                Node::Hole(_) if template => {}
                Node::Hole(h) => {
                    return Err(
                        data_error("a filled insertion before serialization").at(h.range.clone())
                    );
                }
                Node::Text(t) => {
                    b.text(t)?;
                    if !t.chars().all(scalar) {
                        return Err(data_error("printable Unicode text, tabs or line endings"));
                    }
                    if let Some((parent, range)) = ancestors.last()
                        && matches!(
                            parent.as_str(),
                            "table" | "tbody" | "thead" | "tr" | "colgroup" | "ul" | "ol" | "dl"
                        )
                        && !t.trim().is_empty()
                    {
                        return Err(profile(
                            "direct text",
                            format!("children of <{parent}>"),
                            child_elements(parent),
                        )
                        .at(range.clone()));
                    }
                }
                Node::Element {
                    name,
                    attributes,
                    children,
                    range,
                    ..
                } => {
                    validate_element(name, attributes, children, range, ancestors, b, template)?;
                    ancestors.push((name.clone(), range.clone()));
                    walk(children, ancestors, b, template)?;
                    ancestors.pop();
                }
            }
        }
        Ok(())
    }
    walk(nodes, &mut vec![], &mut Budget::default(), template)
}
fn validate_element(
    name: &str,
    attributes: &[Attribute],
    children: &[Node],
    range: &Range<usize>,
    ancestors: &[(String, Range<usize>)],
    b: &mut Budget,
    template: bool,
) -> Result<()> {
    if ancestors.len() >= MAX_DEPTH {
        return Err(
            budget("nesting depth", Some(MAX_DEPTH), Some(ancestors.len() + 1)).at(range.clone()),
        );
    }
    let component = template && (name.is_empty() || name.as_bytes()[0].is_ascii_uppercase());
    if !component && !allowed(name) {
        return Err(profile(
            format!("<{name}>"),
            "HTML tag",
            vec!["a supported structural HTML tag".into()],
        )
        .at(range.clone()));
    }
    if void(name) && !children.is_empty() {
        return Err(syntax(
            format!("<{name}> without children"),
            Some("children".into()),
        )
        .at(range.clone()));
    }
    if attributes.len() > 256 {
        return Err(
            budget("attributes per element", Some(256), Some(attributes.len())).at(range.clone()),
        );
    }
    if !component {
        if let Some((parent, _)) = ancestors.last() {
            let valid = match parent.as_str() {
                "table" => matches!(name, "caption" | "colgroup" | "thead" | "tbody"),
                "thead" | "tbody" => name == "tr",
                "tr" => matches!(name, "td" | "th"),
                "colgroup" => name == "col",
                "ul" | "ol" | "menu" => name == "li",
                "dl" => matches!(name, "dt" | "dd"),
                p if p == "p"
                    || phrasing(p)
                    || matches!(p, "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre") =>
                {
                    phrasing(name)
                }
                _ => true,
            };
            if !valid {
                return Err(profile(
                    format!("<{name}>"),
                    format!("children of <{parent}>"),
                    child_elements(parent),
                )
                .at(range.clone()));
            }
            let parents: &[&str] = match name {
                "li" => &["ul", "ol", "menu"],
                "dt" | "dd" => &["dl"],
                "caption" | "colgroup" | "thead" | "tbody" => &["table"],
                "tr" => &["thead", "tbody"],
                "td" | "th" => &["tr"],
                "col" => &["colgroup"],
                _ => &[],
            };
            if !parents.is_empty() && !parents.contains(&parent.as_str()) {
                return Err(profile(
                    format!("<{parent}>"),
                    format!("parent of <{name}>"),
                    parents.iter().map(|n| format!("<{n}>")).collect(),
                )
                .at(range.clone()));
            }
        }
        if name == "a" && ancestors.iter().any(|(a, _)| a == "a") {
            return Err(profile(
                "a nested <a>",
                "link content",
                vec!["text or phrasing content without another link".into()],
            )
            .at(range.clone()));
        }
    }
    let mut seen = std::collections::HashMap::new();
    for attr in attributes {
        b.node(ancestors.len() + 1)
            .map_err(|e| e.at(attr.range.clone()))?;
        if !component {
            if let Some(previous) = seen.insert(&attr.name, attr.range.clone()) {
                return Err(Error {
                    issue: Issue::UnsupportedContent,
                    range: attr.range.clone(),
                    message: "duplicate HTML attribute",
                    evidence: Evidence::DuplicateAttribute {
                        name: attr.name.clone(),
                        previous,
                    },
                });
            }
            if !attribute(name, &attr.name) {
                return Err(profile(
                    &attr.name,
                    format!("attribute of <{name}>"),
                    allowed_attributes(name),
                )
                .at(attr.range.clone()));
            }
        }
        match &attr.value {
            AttributeValue::Text(t) => {
                b.text(t).map_err(|e| e.at(attr.range.clone()))?;
                if !t.chars().all(scalar) || !component && url_attribute(name, &attr.name) {
                    return Err(data_error(
                        "valid text for a text attribute, or a checked URL for a URL attribute",
                    )
                    .at(attr.range.clone()));
                }
                let types = "text checkbox radio number range date time email url search tel password hidden button";
                if name == "input"
                    && attr.name == "type"
                    && !types.split_whitespace().any(|x| x == t)
                {
                    return Err(profile(
                        t,
                        "type of <input>",
                        types.split_whitespace().map(str::to_owned).collect(),
                    )
                    .at(attr.range.clone()));
                }
            }
            AttributeValue::Url(u) => {
                if !url_attribute(name, &attr.name) {
                    return Err(
                        data_error("a URL value only in a URL attribute").at(attr.range.clone())
                    );
                }
                Url::from_data(&u.data()).map_err(|e| e.at(attr.range.clone()))?;
                b.text(&u.text).map_err(|e| e.at(attr.range.clone()))?;
            }
            AttributeValue::Hole(_) if template => {}
            _ => {
                return Err(
                    data_error("a filled attribute insertion before serialization")
                        .at(attr.range.clone()),
                );
            }
        }
    }
    Ok(())
}
fn child_elements(parent: &str) -> Vec<String> {
    let names: &[&str] = match parent {
        "table" => &["<caption>", "<colgroup>", "<thead>", "<tbody>"],
        "thead" | "tbody" => &["<tr>"],
        "tr" => &["<td>", "<th>"],
        "colgroup" => &["<col>"],
        "ul" | "ol" | "menu" => &["<li>"],
        "dl" => &["<dt>", "<dd>"],
        _ => &["phrasing content such as text, <span>, <em> or <strong>"],
    };
    names.iter().map(|n| (*n).into()).collect()
}
pub fn escape(out: &mut String, text: &str, attribute: bool) -> Result<()> {
    for c in text.chars() {
        match c {
            '&' => append(out, "&amp;")?,
            '<' => append(out, "&lt;")?,
            '>' => append(out, "&gt;")?,
            '"' if attribute => append(out, "&quot;")?,
            '\r' => append(out, "&#13;")?,
            _ => append(out, c.encode_utf8(&mut [0; 4]))?,
        }
    }
    Ok(())
}
pub fn render(nodes: &[Node]) -> Result<String> {
    validate(nodes, false)?;
    fn emit(out: &mut String, nodes: &[Node]) -> Result<()> {
        for n in nodes {
            match n {
                Node::Text(t) => escape(out, t, false)?,
                Node::Element {
                    name,
                    attributes,
                    children,
                    ..
                } => {
                    append(out, "<")?;
                    append(out, name)?;
                    for a in attributes {
                        append(out, " ")?;
                        append(out, &a.name)?;
                        append(out, "=\"")?;
                        let t = match &a.value {
                            AttributeValue::Text(t) => t,
                            AttributeValue::Url(u) => &u.text,
                            _ => return Err(data_error("a filled insertion before serialization")),
                        };
                        escape(out, t, true)?;
                        append(out, "\"")?;
                    }
                    append(out, ">")?;
                    if !void(name) {
                        if name == "pre"
                            && matches!(children.first(),Some(Node::Text(t)) if t.starts_with('\n'))
                        {
                            append(out, "\n")?;
                        }
                        emit(out, children)?;
                        append(out, "</")?;
                        append(out, name)?;
                        append(out, ">")?;
                    }
                }
                _ => return Err(data_error("a filled insertion before serialization")),
            }
        }
        Ok(())
    }
    let mut out = String::new();
    emit(&mut out, nodes)?;
    Ok(out)
}
pub fn data(nodes: &[Node]) -> Result<Value> {
    let mut merged: Vec<Node> = vec![];
    for node in nodes {
        if let Node::Text(t) = node {
            if t.is_empty() {
                continue;
            }
            if let Some(Node::Text(prior)) = merged.last_mut() {
                prior.push_str(t);
                continue;
            }
        }
        merged.push(node.clone());
    }
    Ok(a(merged
        .iter()
        .map(|n| {
            Ok(match n {
                Node::Text(t) => a(vec![s("text"), s(t)]),
                Node::Element {
                    name,
                    attributes,
                    children,
                    ..
                } => a(vec![
                    s("element"),
                    s(name),
                    a(attributes
                        .iter()
                        .map(attribute_data)
                        .collect::<Result<_>>()?),
                    data(children)?,
                ]),
                _ => return Err(data_error("a filled insertion before serialization")),
            })
        })
        .collect::<Result<_>>()?))
}
pub fn attribute_data(attr: &Attribute) -> Result<Value> {
    Ok(a(vec![
        s(&attr.name),
        match &attr.value {
            AttributeValue::Text(t) => a(vec![s("text"), s(t)]),
            AttributeValue::Url(u) => u.data(),
            _ => return Err(data_error("a filled insertion before serialization")),
        },
    ]))
}
pub fn read_attribute(v: &Value) -> Result<Attribute> {
    let v = array(v)?;
    if v.len() != 2 {
        return Err(data_error("an attribute record with name and value"));
    }
    let value = array(&v[1])?;
    let value = match value.first().map(string).transpose()? {
        Some("text") if value.len() == 2 => AttributeValue::Text(string(&value[1])?.into()),
        Some("url") => AttributeValue::Url(Url::from_data(&v[1])?),
        _ => return Err(data_error("an attribute value tagged text or url")),
    };
    Ok(Attribute {
        name: string(&v[0])?.into(),
        value,
        range: 0..0,
    })
}
pub fn from_data(v: &Value) -> Result<Vec<Node>> {
    fn read(v: &Value, depth: usize, b: &mut Budget) -> Result<Vec<Node>> {
        b.node(depth)?;
        array(v)?
            .iter()
            .map(|v| {
                b.node(depth)?;
                let v = array(v)?;
                match v.first().map(string).transpose()? {
                    Some("text") if v.len() == 2 => Ok(Node::Text(string(&v[1])?.into())),
                    Some("element") if v.len() == 4 => Ok(Node::Element {
                        name: string(&v[1])?.into(),
                        attributes: array(&v[2])?
                            .iter()
                            .map(read_attribute)
                            .collect::<Result<_>>()?,
                        children: read(&v[3], depth + 1, b)?,
                        range: 0..0,
                        closing: None,
                    }),
                    _ => Err(data_error(
                        "a text record with two fields or an element record with four fields",
                    )),
                }
            })
            .collect()
    }
    let nodes = read(v, 0, &mut Budget::default())?;
    validate(&nodes, false)?;
    Ok(nodes)
}
