//! LSP presentation of current compiler declarations, scopes and semantic facts.
use crate::workspace::{Analysis, Fact, Position, byte_offset, location};
use rava_compiler::editor::{CallAssistance, Compatibility, Symbol, catalog_type};
use rava_source::{SourceSnapshot, Span};
use rava_syntax::{Kind, Token};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub const TOKEN_TYPES: &[&str] = &[
    "namespace",
    "type",
    "enum",
    "function",
    "variable",
    "parameter",
    "property",
    "ravaRule",
    "ravaConstructor",
    "ravaEffect",
    "ravaArgumentLabel",
    "ravaQueryStage",
];
const QUERY_PHRASES: &[&str] = &[
    "keep those where",
    "then transform each to",
    "then group by",
    "then sort by",
    "then take first",
    "then unique by",
    "then join with",
    "then left join with",
    "then calculate count",
    "then calculate sum of",
    "then calculate average of",
    "then calculate minimum of",
    "then calculate maximum of",
];

fn declarations(analysis: &Analysis, uri: &str) -> Vec<Symbol> {
    let Some(module) = analysis.modules.get(uri) else {
        return Vec::new();
    };
    let Some(source) = analysis.sources.get(uri) else {
        return Vec::new();
    };
    let mut symbols = rava_compiler::editor::symbols(module, source.text().len());
    for symbol in &mut symbols {
        if matches!(symbol.role, "local" | "constant") && symbol.ty.is_none() {
            symbol.ty = analysis
                .facts
                .iter()
                .find(|f| {
                    f.kind == "declaration"
                        && f.location.uri == uri
                        && f.location.bytes == symbol.span.range()
                })
                .and_then(|f| f.ty.clone());
            if symbol.ty.is_none() {
                symbol.ty = analysis
                    .completion_type(uri, symbol.span.range().start)
                    .cloned();
            }
        }
    }
    symbols
}
fn visible(analysis: &Analysis, uri: &str, byte: usize) -> Vec<(u8, Symbol)> {
    let mut values = declarations(analysis, uri)
        .into_iter()
        .filter(|s| s.visible(byte))
        .map(|s| {
            (
                if matches!(s.role, "local" | "parameter" | "type_parameter") {
                    0
                } else {
                    1
                },
                s,
            )
        })
        .collect::<Vec<_>>();
    if let Some(module) = analysis.modules.get(uri) {
        for import in &module.imports {
            if let Some(target) = analysis.imported_uri(uri, &import.alias, import.span) {
                for mut s in declarations(analysis, &target)
                    .into_iter()
                    .filter(|s| s.public)
                {
                    s.name = format!("{}.{}", import.alias, s.name);
                    s.owner = s.owner.map(|o| format!("{}.{o}", import.alias));
                    values.push((2, s));
                }
            }
        }
    }
    // Inner lexical scopes and the latest visible declaration win shadowing.
    values.sort_by_key(|(rank, s)| {
        (
            *rank,
            s.scope.len(),
            std::cmp::Reverse(s.available_after),
            s.name.clone(),
        )
    });
    let mut seen = BTreeSet::new();
    values.retain(|(_, s)| seen.insert((s.name.clone(), s.owner.clone())));
    values
}
fn tokens(analysis: &Analysis, uri: &str) -> Vec<Token> {
    analysis
        .modules
        .get(uri)
        .map(|m| m.tokens.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|t| {
            !matches!(
                t.kind,
                Kind::Space
                    | Kind::Comment
                    | Kind::Newline
                    | Kind::Indent
                    | Kind::Dedent
                    | Kind::Eof
            )
        })
        .collect()
}
fn word(token: &Token) -> Option<&str> {
    match &token.kind {
        Kind::Word(s) | Kind::Phrase(s) => Some(s),
        _ => None,
    }
}
fn phrase(tokens: &[Token]) -> String {
    let mut result = String::new();
    let mut dot = false;
    for t in tokens {
        if let Some(w) = word(t) {
            if !result.is_empty() && !dot {
                result.push(' ')
            }
            result.push_str(w);
            dot = false;
        } else if t.kind == Kind::Symbol('.') {
            result.push('.');
            dot = true;
        }
    }
    result
}
#[derive(Debug)]
struct CallSite {
    name: String,
    callee: Span,
    labels: BTreeSet<String>,
    active: Option<String>,
    argument_start: usize,
    editing_label: Option<String>,
}
fn declaration_boundary(source: &SourceSnapshot, token: &Token) -> bool {
    source
        .position(token.span.range().start)
        .is_ok_and(|p| p.byte_column == 1)
        && matches!(
            word(token),
            Some("def" | "public" | "type" | "alias" | "rule" | "domain" | "import")
        )
}
fn opens_before(source: &SourceSnapshot, tokens: &[Token], byte: usize) -> Vec<usize> {
    let mut stack = Vec::new();
    for (i, token) in tokens
        .iter()
        .enumerate()
        .take_while(|(_, t)| t.span.range().start < byte)
    {
        if declaration_boundary(source, token) {
            stack.clear();
        }
        match token.kind {
            Kind::Symbol('(' | '[' | '{') => stack.push(i),
            Kind::Symbol(close @ (')' | ']' | '}')) => {
                let open = match close {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if stack
                    .last()
                    .is_some_and(|i| tokens[*i].kind == Kind::Symbol(open))
                {
                    stack.pop();
                } else {
                    stack.clear();
                }
            }
            _ => {}
        }
    }
    stack
}
fn call_site(source: &SourceSnapshot, tokens: &[Token], byte: usize) -> Option<CallSite> {
    for open in opens_before(source, tokens, byte).into_iter().rev() {
        if tokens[open].kind != Kind::Symbol('(') {
            continue;
        }
        let mut call = open;
        while call > 0
            && (word(&tokens[call - 1]).is_some() || tokens[call - 1].kind == Kind::Symbol('.'))
        {
            call -= 1;
            if word(&tokens[call]) == Some("call") {
                break;
            }
        }
        if word(&tokens[call]) != Some("call") {
            continue;
        }
        let name = phrase(&tokens[call + 1..open]);
        if name.is_empty() {
            continue;
        }
        let mut labels = BTreeSet::new();
        let mut active = None;
        let mut editing_label = None;
        let mut depth = 0;
        let mut argument_start = tokens[open].span.range().end;
        for (i, t) in tokens.iter().enumerate().skip(open + 1) {
            if declaration_boundary(source, t) {
                break;
            }
            match t.kind {
                Kind::Symbol('(' | '[' | '{') => depth += 1,
                Kind::Symbol(')' | ']' | '}') => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                Kind::Symbol(',') if depth == 0 && t.span.range().start < byte => {
                    active = None;
                    argument_start = t.span.range().end;
                }
                Kind::Symbol(':') if depth == 0 => {
                    if let Some(label_token) = i.checked_sub(1).and_then(|i| tokens.get(i))
                        && let Some(label) = word(label_token)
                    {
                        if label_token.span.range().start <= byte
                            && byte <= label_token.span.range().end
                        {
                            editing_label = Some(label.into());
                        } else {
                            labels.insert(label.into());
                        }
                        if t.span.range().start < byte {
                            active = Some(label.into());
                        }
                    }
                }
                _ => {}
            }
        }
        return Some(CallSite {
            callee: source
                .span(tokens[call + 1].span.range().start..tokens[open - 1].span.range().end)
                .ok()?,
            name,
            labels,
            active,
            argument_start,
            editing_label,
        });
    }
    None
}

enum ProjectionContext {
    Binding { span: Span, fields: Vec<String> },
    Qualifier(String),
    Unavailable,
}
struct CursorContext {
    start: usize,
    end: usize,
    call: Option<CallSite>,
    effects: Option<BTreeSet<String>>,
    projection: Option<ProjectionContext>,
}
fn projection_separator(token: &Token) -> bool {
    matches!(token.kind, Kind::Possessive | Kind::Symbol('.'))
}
/// Parse only the written name/projection spine; types remain compiler-owned.
fn receiver_path(tokens: &[Token], end: usize, depth: usize) -> Option<(usize, Vec<String>)> {
    if end == 0 || depth >= rava_syntax::MAX_DEPTH {
        return None;
    }
    let last = &tokens[end - 1];
    if let Some(name) = word(last) {
        if end >= 2 && projection_separator(&tokens[end - 2]) {
            let (start, mut path) = receiver_path(tokens, end - 2, depth + 1)?;
            path.push(name.into());
            return Some((start, path));
        }
        return Some((end - 1, vec![name.into()]));
    }
    if last.kind == Kind::Symbol(')') {
        let mut nesting = 1;
        for open in (0..end - 1).rev() {
            match tokens[open].kind {
                Kind::Symbol(')') => nesting += 1,
                Kind::Symbol('(') => {
                    nesting -= 1;
                    if nesting == 0 {
                        let (start, path) = receiver_path(tokens, end - 1, depth + 1)?;
                        if start != open + 1 {
                            return None;
                        }
                        // A parenthesized binding is a receiver. A call's
                        // argument list does not become that call's receiver.
                        let mut before = open;
                        while before > 0
                            && (word(&tokens[before - 1]).is_some()
                                || tokens[before - 1].kind == Kind::Symbol('.'))
                        {
                            before -= 1;
                            if word(&tokens[before]) == Some("call") {
                                return None;
                            }
                        }
                        return Some((open, path));
                    }
                }
                _ => {}
            }
        }
    }
    None
}
impl CursorContext {
    fn new(
        source: &SourceSnapshot,
        tokens: &[Token],
        available: &[(u8, Symbol)],
        byte: usize,
    ) -> Self {
        let mut start = byte;
        let identifier = |c: char| c.is_ascii_alphanumeric() || c == '_';
        while start > 0
            && source.text()[..start]
                .chars()
                .next_back()
                .is_some_and(identifier)
        {
            start -= 1;
        }
        let mut end = byte;
        while end < source.text().len()
            && source.text()[end..].chars().next().is_some_and(identifier)
        {
            end += 1;
        }
        let prior = tokens
            .iter()
            .filter(|t| t.span.range().start < byte)
            .collect::<Vec<_>>();
        for token in prior.iter().rev() {
            if word(token) == Some("call") {
                let after = token.span.range().end;
                let after = source.text()[after..byte]
                    .rfind('.')
                    .map_or(after, |dot| after + dot + 1);
                start = after + source.text()[after..byte].len()
                    - source.text()[after..byte].trim_start().len();
                let tail_start = end;
                for following in tokens.iter().filter(|t| t.span.range().start >= tail_start) {
                    if source.text()[end..following.span.range().start].contains(['\n', '\r'])
                        || (word(following).is_none() && following.kind != Kind::Symbol('.'))
                    {
                        break;
                    }
                    end = following.span.range().end;
                }
                break;
            }
            if word(token).is_none() && token.kind != Kind::Symbol('.') {
                break;
            }
        }
        let line = source.text()[..byte]
            .rfind(['\n', '\r'])
            .map_or(0, |i| i + 1);
        let line_prefix = source.text()[line..byte].trim_start();
        if !line_prefix.is_empty() && QUERY_PHRASES.iter().any(|p| p.starts_with(line_prefix)) {
            start = byte - line_prefix.len();
        }

        let effects = opens_before(source, tokens, byte)
            .last()
            .copied()
            .filter(|open| {
                tokens[*open].kind == Kind::Symbol('[')
                    && *open > 0
                    && word(&tokens[*open - 1]) == Some("requires")
            })
            .map(|open| {
                let mut present = BTreeSet::new();
                for token in &tokens[open + 1..] {
                    if matches!(token.kind, Kind::Symbol(']'))
                        || declaration_boundary(source, token)
                    {
                        break;
                    }
                    if let Some(name) = word(token)
                        && !(token.span.range().start <= byte && byte <= token.span.range().end)
                    {
                        present.insert(name.to_string());
                    }
                }
                present
            });
        let preceding = tokens.partition_point(|t| t.span.range().end <= start);
        let projection = preceding
            .checked_sub(1)
            .filter(|i| projection_separator(&tokens[*i]))
            .map(|separator| {
                let Some((_, path)) = receiver_path(tokens, separator, 0) else {
                    return ProjectionContext::Unavailable;
                };
                // Visible binding identity, rather than its displayed type,
                // anchors each projection query.
                for length in (1..=path.len()).rev() {
                    let name = path[..length].join(".");
                    if let Some((_, symbol)) = available.iter().find(|(_, s)| {
                        s.name == name && matches!(s.role, "parameter" | "local" | "constant")
                    }) {
                        return ProjectionContext::Binding {
                            span: symbol.span,
                            fields: path[length..].to_vec(),
                        };
                    }
                }
                if tokens[separator].kind == Kind::Symbol('.') {
                    ProjectionContext::Qualifier(path.join("."))
                } else {
                    ProjectionContext::Unavailable
                }
            });
        Self {
            start,
            end,
            call: call_site(source, tokens, byte),
            effects,
            projection,
        }
    }
}
#[derive(Clone)]
struct Signature {
    name: String,
    parameters: Vec<(String, String)>,
    result: String,
    effects: Vec<String>,
}
impl Signature {
    fn text(&self) -> String {
        let mut s = format!(
            "{}\n({})\n→ {}",
            self.name,
            self.parameters
                .iter()
                .map(|(l, t)| format!("{l}: {t}"))
                .collect::<Vec<_>>()
                .join(", "),
            self.result
        );
        if !self.effects.is_empty() {
            s.push_str(&format!("\nrequires [{}]", self.effects.join(", ")));
        }
        s
    }
}
fn signature(analysis: &Analysis, uri: &str, byte: usize, name: &str) -> Option<Signature> {
    if let Some((_, s)) = visible(analysis, uri, byte)
        .into_iter()
        .find(|(_, s)| s.name == name)
    {
        if s.role != "function" {
            let ty = s.ty.as_ref()?;
            let text = format!("def inspect(value of {ty}) ret Unit =\n  return ()\n");
            let source = rava_source::SourceStore::default()
                .add(
                    "signature",
                    text.as_bytes(),
                    rava_source::SourceLimit::default(),
                )
                .ok()?;
            let module = rava_syntax::parse(&source).ok()?;
            let rava_syntax::Type::Function(f) = &module.functions.first()?.parameters.first()?.ty
            else {
                return None;
            };
            return Some(Signature {
                name: s.name,
                parameters: f
                    .parameters
                    .iter()
                    .map(|(l, t)| (l.clone(), rava_compiler::editor::display_type(t)))
                    .collect(),
                result: rava_compiler::editor::display_type(&f.result),
                effects: f.effects.clone(),
            });
        }
        return Some(Signature {
            name: s.name,
            parameters: s.parameters,
            result: s.ty.unwrap_or_else(|| "?".into()),
            effects: s.effects,
        });
    }
    let p = rava_compiler::catalog::primitive(name.strip_prefix("Core.").unwrap_or(name))
        .filter(|p| p.available)?;
    Some(Signature {
        name: name.into(),
        parameters: p
            .parameters
            .iter()
            .map(|(l, t)| (l.to_string(), catalog_type(t)))
            .collect(),
        result: catalog_type(p.result),
        effects: p.effects.iter().map(|s| s.to_string()).collect(),
    })
}
fn canonical_call(
    analysis: &Analysis,
    uri: &str,
    byte: usize,
    call: &CallSite,
    candidates: &[Span],
) -> Option<CallAssistance> {
    analysis.receiver_context(uri)?.call_assistance(
        call.callee,
        analysis.sources.get(uri)?.span(byte..byte).ok()?,
        call.active.as_deref().or(call.editing_label.as_deref()),
        candidates,
    )
}
fn call_signature(
    analysis: &Analysis,
    uri: &str,
    byte: usize,
    call: &CallSite,
    checked: Option<&CallAssistance>,
) -> Option<Signature> {
    checked
        .map(|checked| Signature {
            name: call.name.clone(),
            parameters: checked.parameters.clone(),
            result: checked.result.clone(),
            effects: checked.effects.clone(),
        })
        .or_else(|| signature(analysis, uri, byte, &call.name))
}
pub fn signature_help(analysis: &Analysis, uri: &str, position: Position) -> Value {
    let Some(byte) = analysis
        .sources
        .get(uri)
        .and_then(|s| byte_offset(s, position))
    else {
        return Value::Null;
    };
    let source = &analysis.sources[uri];
    let tokens = tokens(analysis, uri);
    let available = visible(analysis, uri, byte);
    let context = CursorContext::new(source, &tokens, &available, byte);
    let Some(call) = context.call else {
        return Value::Null;
    };
    let checked = canonical_call(analysis, uri, byte, &call, &[]);
    let Some(sig) = call_signature(analysis, uri, byte, &call, checked.as_ref()) else {
        return Value::Null;
    };
    let active = call
        .active
        .as_ref()
        .or(call.editing_label.as_ref())
        .and_then(|label| sig.parameters.iter().position(|(l, _)| l == label))
        .or_else(|| {
            sig.parameters
                .iter()
                .position(|(l, _)| !call.labels.contains(l))
        })
        .unwrap_or(0);
    json!({"signatures":[{"label":sig.text(),"parameters":sig.parameters.iter().map(|(l,t)|json!({"label":format!("{l}: {t}")})).collect::<Vec<_>>()}],"activeSignature":0,"activeParameter":active})
}
fn completion_kind(role: &str) -> u32 {
    match role {
        "function" => 3,
        "record" | "alias" | "type_parameter" => 7,
        "variant" => 13,
        "constructor" => 20,
        "field" => 5,
        "rule" => 3,
        "parameter" | "local" => 6,
        _ => 12,
    }
}
/// What the editor supports for completion.
#[derive(Clone, Copy, Debug, Default)]
pub struct CompletionOptions {
    /// The editor accepts snippet text, so an accepted function writes its labels as tab stops.
    pub snippets: bool,
}
pub fn completion(analysis: &Analysis, uri: &str, position: Position) -> Value {
    completion_with(analysis, uri, position, CompletionOptions::default())
}
/// A public function of a bundled module, for completion before its module is imported.
struct LibraryFunction {
    domain: String,
    alias: &'static str,
    name: String,
    parameters: Vec<(String, String)>,
    result: String,
}
fn library_functions() -> &'static [LibraryFunction] {
    static FUNCTIONS: std::sync::OnceLock<Vec<LibraryFunction>> = std::sync::OnceLock::new();
    FUNCTIONS.get_or_init(|| {
        let mut out = Vec::new();
        let mut store = rava_source::SourceStore::default();
        for file in rava_stdlib::PAYLOAD_FILES {
            let Some(path) = file.path.strip_suffix(".rava") else {
                continue;
            };
            let domain = path.replace('/', ".");
            let Some(alias) = rava_core::standard::module_alias(&domain) else {
                continue;
            };
            let Ok(source) = store.add(file.path, file.bytes, rava_source::SourceLimit::default())
            else {
                continue;
            };
            let Ok(module) = rava_syntax::parse(&source) else {
                continue;
            };
            for function in &module.functions {
                if !module.public.contains(&format!("value:{}", function.name))
                    || function.name.starts_with('_')
                {
                    continue;
                }
                out.push(LibraryFunction {
                    domain: domain.clone(),
                    alias,
                    name: function.name.clone(),
                    parameters: function
                        .parameters
                        .iter()
                        .map(|p| (p.label.clone(), rava_compiler::editor::display_type(&p.ty)))
                        .collect(),
                    result: rava_compiler::editor::display_type(&function.result),
                });
            }
        }
        out
    })
}
/// The call text an accepted function writes: every label, its type as a placeholder, and a
/// tab stop for each value in order.
fn call_snippet(name: &str, parameters: &[(String, String)]) -> String {
    let escape = |text: &str| {
        text.replace('\\', "\\\\")
            .replace('$', "\\$")
            .replace('}', "\\}")
    };
    let arguments = parameters
        .iter()
        .enumerate()
        .map(|(index, (label, ty))| format!("{label}: ${{{}:{}}}", index + 1, escape(ty)))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{}({arguments})$0", escape(name))
}
/// The edit that adds `import domain as alias` at its place in the sorted import block.
fn import_edit(
    source: &SourceSnapshot,
    module: &rava_syntax::Module,
    domain: &str,
    alias: &str,
) -> Option<Value> {
    let text = format!("import {domain} as {alias}\n");
    let line_of = |span: Span| {
        location(source, span).map(|l| l.range()["start"]["line"].as_u64().unwrap_or(0))
    };
    let line = match module
        .imports
        .iter()
        .find(|import| import.domain.as_str() > domain)
    {
        Some(next) => line_of(next.span)?,
        None => match module.imports.last() {
            Some(last) => line_of(last.span)? + 1,
            None => module
                .domain_span
                .and_then(line_of)
                .map_or(0, |line| line + 1),
        },
    };
    Some(
        json!({"range":{"start":{"line":line,"character":0},"end":{"line":line,"character":0}},"newText":text}),
    )
}
/// Keywords that may come next where the cursor stands, from the words before it on its line.
fn keywords(before: &str, at_margin: bool) -> &'static [&'static str] {
    let trimmed = before.trim_end();
    let last = trimmed
        .rsplit(|c: char| c.is_whitespace() || c == '(')
        .next()
        .unwrap_or("");
    let header = {
        let line = before.trim_start();
        (line.starts_with("def ") || line.starts_with("public def ")) && !line.contains('=')
    };
    if header {
        return &[
            "ret",
            "requires",
            "of",
            "because",
            "Outcome of",
            "Option of",
            "List of",
        ];
    }
    if trimmed.is_empty() {
        return if at_margin {
            &["def", "public", "type", "import", "rule", "alias", "domain"]
        } else {
            &[
                "let",
                "return",
                "yield",
                "when",
                "for",
                "perform",
                "is",
                "has",
                "otherwise",
            ]
        };
    }
    match last {
        "be" | "return" | "yield" | "then" => &[
            "call",
            "when",
            "take",
            "perfect with",
            "imperfect with",
            "present with",
            "absent",
            "not",
            "extract",
            "text",
        ],
        "is" if before.trim_start().starts_with("is") => &[
            "perfect with",
            "imperfect with",
            "present with",
            "absent",
            "anything",
            "empty",
        ],
        "?" => &["because", "otherwise"],
        _ => &[],
    }
}
pub fn completion_with(
    analysis: &Analysis,
    uri: &str,
    position: Position,
    options: CompletionOptions,
) -> Value {
    let Some(source) = analysis.sources.get(uri) else {
        return json!([]);
    };
    let Some(byte) = byte_offset(source, position) else {
        return json!([]);
    };
    let Some(module) = analysis.modules.get(uri) else {
        return json!([]);
    };
    if module.tokens.is_empty() {
        return json!([]);
    }
    if module.tokens.iter().any(|t| {
        (t.span.range().contains(&byte) && matches!(t.kind, Kind::String(_) | Kind::Deferred(_)))
            || (matches!(t.kind, Kind::Comment)
                && t.span.range().start <= byte
                && byte <= t.span.range().end)
    }) {
        return json!([]);
    }
    let tokens = tokens(analysis, uri);
    let available = visible(analysis, uri, byte);
    let context = CursorContext::new(source, &tokens, &available, byte);
    let prefix = &source.text()[context.start..byte];
    let range = location(source, source.span(context.start..context.end).unwrap())
        .unwrap()
        .range();
    let mut items = BTreeMap::new();
    let mut add = |label: String, insert: String, detail: String, kind: u32, rank: u8| {
        if !prefix.is_empty()
            && !label
                .rsplit('.')
                .next()
                .unwrap_or(&label)
                .starts_with(prefix)
            && !label.starts_with(prefix)
        {
            return;
        }
        items.entry(label.clone()).or_insert_with(||json!({"label":label,"kind":kind,"detail":detail,"sortText":format!("{rank}:{label}"),"textEdit":{"range":range,"newText":insert}}));
    };
    let call = context.call;
    let candidates = available
        .iter()
        .filter(|(_, symbol)| matches!(symbol.role, "local" | "parameter" | "constant"))
        .take(256)
        .map(|(_, symbol)| symbol.span)
        .collect::<Vec<_>>();
    let checked = call
        .as_ref()
        .and_then(|call| canonical_call(analysis, uri, byte, call, &candidates));
    if let Some(present) = context.effects {
        // Projects are language 0.1 until 0.2 is activated (Design 112); the
        // activation selects the project's own profile here.
        for effect in rava_core::LanguageProfile::default()
            .effect_names()
            .iter()
            .copied()
        {
            if !present.contains(effect) {
                add(effect.into(), effect.into(), "effect".into(), 14, 0);
            }
        }
        return json!(items.into_values().collect::<Vec<_>>());
    }
    let qualifier = match context.projection {
        Some(ProjectionContext::Binding { span, fields }) => {
            let access = source.span(context.start..context.end).unwrap();
            for (name, ty) in analysis.receiver_fields(uri, span, &fields, access) {
                add(name.clone(), name, ty, 5, 0);
            }
            return json!(items.into_values().collect::<Vec<_>>());
        }
        Some(ProjectionContext::Unavailable) => return json!([]),
        Some(ProjectionContext::Qualifier(name)) => Some(name),
        None => None,
    };
    let qualifier = qualifier.as_deref();
    if let Some(call) = &call
        && call.active.is_none()
        && let Some(sig) = call_signature(analysis, uri, byte, call, checked.as_ref())
    {
        for (label, ty) in sig.parameters {
            if !call.labels.contains(&label) {
                let insert = if call.editing_label.is_some() {
                    label.clone()
                } else {
                    format!("{label}: ")
                };
                add(label, insert, ty, 5, 0);
            }
        }
    }
    for (rank, s) in available.iter().cloned() {
        if s.role == "field" {
            continue;
        }
        let label = if let Some(q) = qualifier {
            let Some(rest) = s.name.strip_prefix(&format!("{q}.")) else {
                continue;
            };
            rest.to_string()
        } else {
            s.name.clone()
        };
        let detail = if s.role == "function" {
            s.signature()
        } else {
            s.ty.clone().unwrap_or_else(|| s.role.into())
        };
        let compatibility = checked
            .as_ref()
            .and_then(|value| value.candidates.iter().find(|(span, _)| *span == s.span))
            .map(|(_, value)| *value);
        let rank = match compatibility {
            Some(Compatibility::Compatible) => 0,
            _ => rank + 1,
        };
        add(label.clone(), label, detail, completion_kind(s.role), rank);
    }
    if qualifier.is_none() || qualifier == Some("Core") {
        for p in rava_compiler::catalog::PRIMITIVES
            .iter()
            .filter(|p| p.available)
        {
            add(p.name.into(), p.name.into(), catalog_type(p.result), 3, 4);
        }
        let mut names = BTreeSet::from([
            "Int",
            "Number",
            "String",
            "Bool",
            "Unit",
            "List",
            "Option",
            "Outcome",
            "Pair",
            "Set",
            "Dictionary",
            "Text",
        ]);
        for p in rava_compiler::catalog::PRIMITIVES
            .iter()
            .filter(|p| p.available)
        {
            for ty in p.parameters.iter().map(|(_, t)| *t).chain([p.result]) {
                for name in ty.split(|c: char| !c.is_ascii_alphanumeric()) {
                    if name.len() > 1 && name.starts_with(char::is_uppercase) {
                        names.insert(name);
                    }
                }
            }
        }
        for name in names {
            add(name.into(), name.into(), "type".into(), 7, 4);
        }
        for shape in rava_core::resources::SHAPES {
            add(shape.name.into(), shape.name.into(), "type".into(), 7, 4);
            if shape.kind == "variant" && shape.constructible {
                for (case, _) in shape.fields {
                    let name = format!("{}.{case}", shape.name);
                    add(name.clone(), name, shape.name.into(), 20, 4);
                }
            }
        }
        if qualifier.is_none() {
            for phrase in QUERY_PHRASES.iter().copied().chain([
                "from",
                "as",
                "perfect",
                "imperfect",
                "present",
                "absent",
            ]) {
                add(phrase.into(), phrase.into(), "Rava syntax".into(), 14, 5);
            }
            if let Some(module) = analysis.modules.get(uri) {
                for i in &module.imports {
                    add(
                        i.alias.clone(),
                        format!("{}.", i.alias),
                        i.domain.clone(),
                        9,
                        3,
                    );
                }
            }
        }
    }
    // Keywords for the place the cursor stands.
    let line_start = source.text()[..context.start]
        .rfind('\n')
        .map_or(0, |at| at + 1);
    let before = &source.text()[line_start..context.start];
    if qualifier.is_none() && call.is_none() {
        let at_margin = !before.starts_with([' ', '\t']);
        for keyword in keywords(before, at_margin) {
            add(
                (*keyword).into(),
                format!("{keyword} "),
                "keyword".into(),
                14,
                6,
            );
        }
    }
    // After `call`, an accepted function writes its labels as tab stops.
    let after_call = {
        let words = before.trim_end();
        let words = qualifier.map_or(words, |q| {
            words
                .strip_suffix(&format!("{q}."))
                .map_or(words, str::trim_end)
        });
        words.ends_with("call") && !source.text()[context.end..].starts_with('(')
    };
    if options.snippets && after_call {
        let mut parameters = BTreeMap::new();
        for (_, s) in &available {
            if s.role == "function" {
                let label = match qualifier {
                    Some(q) => s.name.strip_prefix(&format!("{q}.")).map(str::to_owned),
                    None => Some(s.name.clone()),
                };
                if let Some(label) = label {
                    parameters.insert(label, s.parameters.clone());
                }
            }
        }
        if qualifier.is_none() || qualifier == Some("Core") {
            for p in rava_compiler::catalog::PRIMITIVES
                .iter()
                .filter(|p| p.available)
            {
                parameters.entry(p.name.to_owned()).or_insert_with(|| {
                    p.parameters
                        .iter()
                        .map(|(l, t)| ((*l).to_owned(), catalog_type(t)))
                        .collect()
                });
            }
        }
        for item in items.values_mut() {
            let Some(label) = item["label"].as_str() else {
                continue;
            };
            if let Some(parameters) = parameters.get(label) {
                item["textEdit"]["newText"] = json!(call_snippet(label, parameters));
                item["insertTextFormat"] = json!(2);
            }
        }
    }
    // Functions of bundled modules the file does not import yet; accepting one adds the
    // import at its place in the sorted block.
    if let Some(module) = analysis.modules.get(uri) {
        let imported = module
            .imports
            .iter()
            .map(|i| i.domain.as_str())
            .collect::<BTreeSet<_>>();
        let taken = module
            .imports
            .iter()
            .map(|i| i.alias.as_str())
            .collect::<BTreeSet<_>>();
        for function in library_functions() {
            if imported.contains(function.domain.as_str()) || taken.contains(function.alias) {
                continue;
            }
            let label = match qualifier {
                Some(q) if q == function.alias => function.name.clone(),
                Some(_) => continue,
                None if after_call => format!("{}.{}", function.alias, function.name),
                None => continue,
            };
            if !prefix.is_empty()
                && !function.name.starts_with(prefix)
                && !label.starts_with(prefix)
            {
                continue;
            }
            let Some(edit) = import_edit(source, module, &function.domain, function.alias) else {
                continue;
            };
            let detail = format!(
                "{}({}) ret {} · {}",
                function.name,
                function
                    .parameters
                    .iter()
                    .map(|(l, t)| format!("{l}: {t}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                function.result,
                function.domain
            );
            let mut item = json!({"label":label,"kind":3,"detail":detail,"sortText":format!("7:{label}"),"textEdit":{"range":range,"newText":label},"additionalTextEdits":[edit]});
            if options.snippets && after_call {
                item["textEdit"]["newText"] = json!(call_snippet(&label, &function.parameters));
                item["insertTextFormat"] = json!(2);
            }
            items.entry(label).or_insert(item);
        }
    }
    let mut values = items.into_values().collect::<Vec<_>>();
    values.sort_by(|a, b| a["sortText"].as_str().cmp(&b["sortText"].as_str()));
    json!({"isIncomplete":false,"items":values})
}

pub fn symbols(analysis: &Analysis, uri: &str) -> Value {
    let Some(source) = analysis.sources.get(uri) else {
        return json!([]);
    };
    let metadata = analysis.checked_metadata().ok();
    let symbols = declarations(analysis, uri).into_iter()
        .filter(|s| !matches!(s.role, "local" | "parameter" | "type_parameter" | "field"))
        .filter_map(|s| {
            let selected = selection(source, s.span, &s.name).or_else(|| location(source, s.span))?;
            let mut bytes = s.span.range();
            let mut children = Vec::new();
            if matches!(s.role, "record" | "variant")
                && let Some(metadata) = metadata
                && let Some(owner) = metadata.declarations.iter().find(|row| row.declaration.is_some_and(|span| span.file() == s.span.file() && span.revision() == s.span.revision() && span.range().start <= bytes.start && span.range().end >= bytes.end))
            {
                for association in metadata.key_associations.iter().filter(|a| a.declaration == owner.key) {
                    let Some(clause) = analysis.modules.get(uri)?.comparisons.iter().find(|c| c.clause_span == association.association_span) else { continue; };
                    let at = location(source, clause.clause_span)?;
                    let capability = match clause.capability { rava_syntax::ComparisonCapability::Equality => "equality", rava_syntax::ComparisonCapability::Order => "order" };
                    children.push(json!({"name":format!("supports {capability}"),"detail":format!("using function {}", clause.key),"kind":8,"range":at.range(),"selectionRange":location(source,clause.capability_span)?.range()}));
                    bytes.start = bytes.start.min(clause.clause_span.range().start);
                    bytes.end = bytes.end.max(clause.clause_span.range().end);
                }
            }
            let range = location(source, source.span(bytes).ok()?)?;
            Some(json!({"name":s.name,"detail":s.ty,"kind":match s.role{"function"=>12,"record"=>23,"variant"=>10,"constructor"=>22,_=>13},"range":range.range(),"selectionRange":selected.range(),"children":children}))
        }).collect::<Vec<_>>();
    json!(symbols)
}
fn selection(
    source: &rava_source::SourceSnapshot,
    span: rava_source::Span,
    identity: &str,
) -> Option<crate::workspace::Location> {
    let text = source.slice(span).ok()?;
    let name = identity.rsplit('.').next()?;
    let words = name.split_whitespace().collect::<Vec<_>>();
    let first = *words.first()?;
    let is_name = |c: char| c.is_alphanumeric() || c == '_';
    for (at, _) in text.match_indices(first) {
        if text[..at].chars().next_back().is_some_and(is_name) {
            continue;
        }
        let mut end = at + first.len();
        let mut matches = true;
        for word in &words[1..] {
            let tail = &text[end..];
            let trimmed = tail.trim_start_matches(char::is_whitespace);
            if tail.len() == trimmed.len() || !trimmed.starts_with(word) {
                matches = false;
                break;
            }
            end += tail.len() - trimmed.len() + word.len();
        }
        if matches && !text[end..].chars().next().is_some_and(is_name) {
            return location(
                source,
                source
                    .span(span.range().start + at..span.range().start + end)
                    .ok()?,
            );
        }
    }
    None
}
fn fact_selection(
    analysis: &Analysis,
    written: &crate::refactoring::WrittenNames<'_>,
    fact: &Fact,
) -> Option<crate::workspace::Location> {
    let source = analysis.sources.get(&fact.location.uri)?;
    if fact.kind == "query_stage" {
        let present = fact.presentation(source);
        let end = if fact.identity == "aggregate" {
            fact.location.bytes.end
        } else {
            fact.location.bytes.start
        };
        let text = &source.text()[present.bytes.start..end];
        return location(
            source,
            source
                .span(present.bytes.start..present.bytes.start + text.trim_end().len())
                .ok()?,
        );
    }
    written.selection(fact)
}

/// Same-declaration occurrences in one current, successfully checked document.
pub fn document_highlights(analysis: &Analysis, uri: &str, position: Position) -> Value {
    if !analysis.successful {
        return json!([]);
    }
    let Some(source) = analysis.sources.get(uri) else {
        return json!([]);
    };
    let Some(byte) = crate::workspace::byte_offset(source, position) else {
        return json!([]);
    };
    let mut occurrences = Vec::new();
    let written = crate::refactoring::WrittenNames::new(analysis);
    for fact in analysis.facts.iter().filter(|f| f.location.uri == uri) {
        let category = match (fact.kind.as_str(), fact.role()) {
            ("declaration" | "reference", "record" | "variant" | "alias" | "type") => "type",
            ("declaration" | "reference", "type_parameter") => "type_parameter",
            ("reference", "callable_label") => "callable_label",
            ("declaration" | "reference", "constructor") => "constructor",
            ("declaration" | "reference", "field") | ("projection", _) => "field",
            ("vocabulary", _) | ("declaration" | "reference", "rule" | "noun" | "members") => {
                "vocabulary"
            }
            ("declaration" | "reference", "lambda" | "capture" | "record_constructor") => continue,
            ("declaration" | "reference" | "call", _) => "value",
            _ => continue,
        };
        if fact.identity.starts_with('$') {
            continue;
        }
        if fact.kind == "reference"
            && fact.role() == "constructor"
            && source.text()[fact.location.bytes.clone()]
                .chars()
                .any(|c| !(c.is_alphanumeric() || c == '_' || c == '.'))
        {
            continue;
        }
        let Some(mut at) = fact_selection(analysis, &written, fact).or_else(|| {
            (fact.kind == "reference"
                && fact.role() == "binding"
                && &source.text()[fact.location.bytes.clone()] == "it")
                .then(|| fact.location.clone())
        }) else {
            continue;
        };
        // Exact token boundaries prevent a generated or enclosing fact from
        // turning a substring of another source name into an occurrence.
        let is_name = |c: char| c.is_alphanumeric() || c == '_';
        if source.text()[..at.bytes.start]
            .chars()
            .next_back()
            .is_some_and(is_name)
            || source.text()[at.bytes.end..]
                .chars()
                .next()
                .is_some_and(is_name)
        {
            continue;
        }
        if at.bytes.is_empty() {
            continue;
        }
        let key = if let Some(definition) = &fact.definition {
            (
                category,
                definition.uri.clone(),
                definition.bytes.start,
                definition.bytes.end,
                if category == "callable_label" {
                    fact.identity.rsplit('.').next().unwrap_or("").into()
                } else {
                    String::new()
                },
            )
        } else {
            let identity = if fact.kind == "projection" {
                format!(
                    "{}.{}",
                    fact.details["owner_type"]
                        .as_str()
                        .unwrap_or("")
                        .split(" of ")
                        .next()
                        .unwrap_or(""),
                    fact.identity
                )
            } else {
                fact.identity.clone()
            };
            (category, String::new(), 0, 0, identity)
        };
        // Source coordinates, rather than inferred value types, join the group.
        at.uri = uri.into();
        let kind = if fact.kind == "declaration" {
            3
        } else if category == "value" || category == "field" {
            2
        } else {
            1
        };
        occurrences.push((at, key, kind));
    }
    let selected = occurrences
        .iter()
        .filter(|(at, _, _)| at.bytes.contains(&byte))
        .min_by_key(|(at, _, kind)| (at.bytes.len(), std::cmp::Reverse(*kind)))
        .or_else(|| {
            occurrences
                .iter()
                .filter(|(at, _, _)| at.bytes.end == byte)
                .min_by_key(|(at, _, kind)| (at.bytes.len(), std::cmp::Reverse(*kind)))
        });
    let Some((_, key, _)) = selected else {
        return json!([]);
    };
    let mut result = occurrences
        .iter()
        .filter(|(_, candidate, _)| candidate == key)
        .collect::<Vec<_>>();
    result.sort_by_key(|(at, _, kind)| (at.start, at.end, std::cmp::Reverse(*kind)));
    result.dedup_by_key(|(at, _, _)| (at.start, at.end));
    json!(
        result
            .into_iter()
            .map(|(at, _, kind)| json!({"range":at.range(),"kind":kind}))
            .collect::<Vec<_>>()
    )
}
pub fn semantic_tokens(analysis: &Analysis, uri: &str) -> Value {
    let mut spans = Vec::new();
    let written = crate::refactoring::WrittenNames::new(analysis);
    for fact in analysis.facts.iter().filter(|f| f.location.uri == uri) {
        let token = match fact.kind.as_str() {
            "projection" => 6,
            "call" => 3,
            "vocabulary" => 7,
            "query_stage" => 11,
            "declaration" | "reference" => match fact.role() {
                "function" => 3,
                "record" | "alias" | "type" | "type_parameter" => 1,
                "variant" => 2,
                "parameter" => 5,
                "constructor" => 8,
                "field" => 6,
                "argument_label" | "callable_label" => 10,
                "lambda" => continue,
                _ => 4,
            },
            _ => continue,
        };
        if let Some(loc) = fact_selection(analysis, &written, fact) {
            spans.push((loc, token, u32::from(fact.kind == "declaration")));
        }
        if let Some(args) = fact.details["arguments"].as_array() {
            for arg in args {
                if let (Some(start), Some(label), Some(source)) = (
                    arg["bytes"][0].as_u64(),
                    arg["label"].as_str(),
                    analysis.sources.get(uri),
                ) {
                    let start = start as usize;
                    if let Ok(span) = source.span(start..start + label.len())
                        && source.slice(span).ok() == Some(label)
                        && let Some(loc) = location(source, span)
                    {
                        spans.push((loc, 10, 0));
                    }
                }
            }
        }
    }
    if analysis.successful
        && let Some(module) = analysis.modules.get(uri)
        && let Some(source) = analysis.sources.get(uri)
    {
        let tokens = tokens(analysis, uri);
        for function in &module.functions {
            let mut requires = false;
            for token in tokens
                .iter()
                .filter(|t| function.span.range().contains(&t.span.range().start))
            {
                if word(token) == Some("requires") {
                    requires = true;
                    continue;
                }
                if requires && token.kind == Kind::Symbol(']') {
                    break;
                }
                if requires
                    && word(token).is_some_and(|w| function.effects.iter().any(|e| e == w))
                    && let Some(loc) = location(source, token.span)
                {
                    spans.push((loc, 9, 0));
                }
            }
        }
    }
    spans.sort_by_key(|(l, t, m)| (l.start, l.end, *t, *m));
    spans.dedup_by(|a, b| a.0.start == b.0.start && a.0.end == b.0.end);
    let mut data = Vec::new();
    let mut previous = Position::default();
    let mut last_end = Position::default();
    for (loc, token, modifier) in spans {
        if loc.start.line != loc.end.line || loc.start >= loc.end || loc.start < last_end {
            continue;
        }
        let line = loc.start.line - previous.line;
        let col = if line == 0 {
            loc.start.character - previous.character
        } else {
            loc.start.character
        };
        data.extend([
            line,
            col,
            loc.end.character - loc.start.character,
            token as usize,
            modifier as usize,
        ]);
        previous = loc.start;
        last_end = loc.end;
    }
    json!({"data":data})
}
pub fn inlay_hints(analysis: &Analysis, uri: &str, range: &Value, enabled: bool) -> Value {
    if !enabled {
        return json!([]);
    }
    let Some(start) = Position::from_json(&range["start"]) else {
        return json!([]);
    };
    let Some(end) = Position::from_json(&range["end"]) else {
        return json!([]);
    };
    let mut hints = Vec::new();
    let written = crate::refactoring::WrittenNames::new(analysis);
    let declarations = declarations(analysis, uri);
    for fact in analysis.facts.iter().filter(|f| f.location.uri == uri) {
        if fact.kind == "call"
            && let Some(arguments) = fact.details["type_arguments"].as_array()
            && !arguments.is_empty()
            && let Some(at) = fact_selection(analysis, &written, fact)
            && start <= at.end
            && at.end <= end
        {
            let label = arguments
                .iter()
                .filter_map(|v| Some(format!("{} = {}", v["name"].as_str()?, v["type"].as_str()?)))
                .collect::<Vec<_>>()
                .join(", ");
            hints.push(json!({"position":at.end.json(),"label":format!(" [{label}]"),"kind":1,"paddingLeft":true}));
        }
        let hint = if fact.kind == "declaration" && fact.role() == "local" {
            declarations
                .iter()
                .find(|s| s.inferred && s.span.range() == fact.location.bytes)
                .and_then(|s| {
                    fact.ty
                        .as_ref()
                        .map(|ty| (s.span.range().end, format!(": {ty}")))
                })
        } else if fact.kind == "query_stage" {
            fact.details["row_type"].as_str().map(|ty| {
                (
                    fact.location.bytes.end,
                    format!(
                        " row {}: {ty}",
                        fact.details["row_binding"].as_str().unwrap_or("it")
                    ),
                )
            })
        } else if fact.kind == "call" && !fact.effects.is_empty() {
            Some((
                fact.location.bytes.end,
                format!(" requires [{}]", fact.effects.join(", ")),
            ))
        } else {
            None
        };
        if let Some((byte, label)) = hint
            && let Some(source) = analysis.sources.get(uri)
            && let Ok(span) = source.span(byte..byte)
            && let Some(loc) = location(source, span)
            && start <= loc.start
            && loc.start <= end
        {
            hints.push(
                json!({"position":loc.start.json(),"label":label,"kind":1,"paddingLeft":true}),
            );
        }
    }
    hints.sort_by_key(|v| {
        (
            v["position"]["line"].as_u64(),
            v["position"]["character"].as_u64(),
            v["label"].as_str().unwrap_or("").to_string(),
        )
    });
    hints.dedup();
    json!(hints)
}
/// Quick fixes that the request's diagnostics carry: a proposal on `E_IMPORT` whose edits all
/// change a project's `rava.toml`, as when a bundled module is missing from `[standard]`. They
/// need no analysis, so they are offered even when the project does not load.
pub fn carried_fixes(diagnostics: &Value) -> Vec<Value> {
    let mut actions = Vec::new();
    for diagnostic in diagnostics.as_array().into_iter().flatten() {
        if diagnostic["code"] != "E_IMPORT" {
            continue;
        }
        let proposals = &diagnostic["data"]["explanation"]["proposals"];
        for proposal in proposals.as_array().into_iter().flatten() {
            let mut changes = serde_json::Map::new();
            let edits = proposal["edits"].as_array().into_iter().flatten();
            let mut complete = true;
            for edit in edits {
                let at = &edit["location"];
                let manifest = at["source"]
                    .as_str()
                    .map(Path::new)
                    .filter(|path| path.file_name() == Some("rava.toml".as_ref()));
                // Locations count lines and UTF-16 columns from 1; the editor counts from 0.
                let point = |line: &str, column: &str| {
                    Some(json!({"line": at[line].as_u64()?.checked_sub(1)?,
                        "character": at[column].as_u64()?.checked_sub(1)?}))
                };
                let (Some(manifest), Some(start), Some(end), Some(text)) = (
                    manifest,
                    point("line", "utf16_column"),
                    point("end_line", "end_utf16_column"),
                    edit["replacement"].as_str(),
                ) else {
                    complete = false;
                    break;
                };
                let Ok(target) = crate::workspace::uri_from_path(manifest) else {
                    complete = false;
                    break;
                };
                if let Value::Array(list) = changes.entry(target).or_insert_with(|| json!([])) {
                    list.push(json!({"range": {"start": start, "end": end}, "newText": text}));
                }
            }
            let title = proposal["message"].as_str().unwrap_or_default();
            if complete && !changes.is_empty() && !title.is_empty() {
                actions.push(
                    json!({"title": title.trim_end_matches(':'), "kind": "quickfix",
                    "diagnostics": [diagnostic], "isPreferred": true,
                    "edit": {"changes": changes}}),
                );
            }
        }
    }
    actions
}

pub fn code_actions(analysis: &Analysis, uri: &str, requested: &Value) -> Value {
    if analysis
        .source_role(uri)
        .is_some_and(|role| role != rava_compiler::package::local::SourceRole::Application)
    {
        return json!([]);
    }
    if matches!(
        analysis.origins.get(uri),
        Some(rava_compiler::package::ModuleOrigin::Standard { .. })
    ) {
        return json!([]);
    }
    let Some(source) = analysis.sources.get(uri) else {
        return json!([]);
    };
    let mut actions = Vec::new();
    if let Ok(formatted) = crate::format(source, crate::FormatOptions::canonical())
        && formatted.changed
    {
        let range = location(source, source.span(0..source.text().len()).unwrap())
            .unwrap()
            .range();
        actions.push(json!({"title":"Format Rava document","kind":"source.format","edit":{"changes":{uri:[{"range":range,"newText":formatted.text}]}}}));
    }
    let Some(begin) = Position::from_json(&requested["start"]) else {
        return json!(actions);
    };
    let Some(end) = Position::from_json(&requested["end"]) else {
        return json!(actions);
    };
    let tokens = tokens(analysis, uri);
    for diagnostic in analysis.diagnostics.get(uri).into_iter().flatten() {
        let Some(at) = Position::from_json(&diagnostic["range"]["start"]) else {
            continue;
        };
        let Some(to) = Position::from_json(&diagnostic["range"]["end"]) else {
            continue;
        };
        if at > end || to < begin {
            continue;
        }
        let Some(byte) = byte_offset(source, at) else {
            continue;
        };
        let mut candidates = Vec::new();
        if matches!(diagnostic["code"].as_str(), Some("E_PARSE" | "E_LABEL"))
            && let Some(call) = call_site(source, &tokens, byte)
            && call.active.is_none()
            && let Some(sig) = signature(analysis, uri, byte, &call.name)
        {
            let missing = sig
                .parameters
                .iter()
                .filter(|(l, _)| !call.labels.contains(l))
                .collect::<Vec<_>>();
            if let [(label, _)] = missing.as_slice() {
                let start = call.argument_start + source.text()[call.argument_start..].len()
                    - source.text()[call.argument_start..].trim_start().len();
                candidates.push((
                    format!("Insert argument label {label}"),
                    start..start,
                    format!("{label}: "),
                ));
            }
        }
        if diagnostic["code"] == "E_AMBIGUOUS_CONSTRUCTOR"
            && let Some(stop) = byte_offset(source, to)
        {
            let name = &source.text()[byte..stop];
            for (_, symbol) in visible(analysis, uri, byte)
                .into_iter()
                .filter(|(_, s)| s.role == "constructor" && s.name.rsplit('.').next() == Some(name))
            {
                candidates.push((
                    format!("Qualify as {}", symbol.name),
                    byte..stop,
                    symbol.name,
                ));
            }
        }
        if candidates.len() > 32 {
            continue;
        }
        let valid = candidates
            .into_iter()
            .filter(|(_, bytes, text)| {
                let mut candidate = source.text().to_owned();
                candidate.replace_range(bytes.clone(), text);
                let mut workspace = crate::workspace::ToolingWorkspace::default();
                for (source_uri, snapshot) in &analysis.sources {
                    if source_uri.ends_with(".rava")
                        && workspace
                            .open(
                                source_uri,
                                0,
                                if source_uri == uri {
                                    &candidate
                                } else {
                                    snapshot.text()
                                },
                            )
                            .is_err()
                    {
                        return false;
                    }
                }
                workspace.analyze(uri).is_ok_and(|a| a.successful)
            })
            .collect::<Vec<_>>();
        if let [(title, bytes, text)] = valid.as_slice()
            && let Ok(span) = source.span(bytes.clone())
            && let Some(at) = location(source, span)
        {
            actions.push(json!({"title":title,"kind":"quickfix","diagnostics":[diagnostic],"isPreferred":true,"edit":{"changes":{uri:[{"range":at.range(),"newText":text}]}}}));
        }
    }
    json!(actions)
}

#[cfg(test)]
mod library_completion_tests {
    #[test]
    fn library_functions_cover_the_bundled_modules() {
        let functions = super::library_functions();
        assert!(
            functions
                .iter()
                .any(|f| f.domain == "Rava.Text" && f.name == "make paragraph text")
        );
        assert!(
            functions
                .iter()
                .any(|f| f.domain == "Rava.Json" && f.name == "string at")
        );
    }
}
