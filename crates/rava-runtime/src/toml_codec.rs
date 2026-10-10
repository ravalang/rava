//! Bounded TOML 1.0 adapter and canonical writer (Design 123).
use super::{RuntimeError, string_unicode::Meter};
use std::fmt::Write;
use toml_datetime::Datetime;
use toml_edit::{Item, Value};
pub(super) const MAX_BYTES: usize = 1 << 20;
pub(super) const MAX_NODES: usize = 16384;
pub(super) const MAX_DEPTH: usize = 128;
#[derive(Debug)]
pub(super) enum Node {
    String(String),
    Integer(Option<i64>),
    Float(f64),
    Bool(bool),
    Temporal(usize, Datetime, bool),
    InvalidTemporal,
    Array(Vec<Node>),
    Table(Vec<(String, Node)>),
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    Field(String),
    Element(usize),
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Issue {
    Syntax(usize),
    Invalid(Vec<Step>, usize),
}
impl Node {
    pub fn storage(&self, m: &mut Meter<'_>) -> Result<usize, RuntimeError> {
        m.tick()?;
        fn add(a: usize, b: usize) -> Result<usize, RuntimeError> {
            a.checked_add(b).ok_or(RuntimeError::budget(
                "TOML scratch bytes",
                usize::MAX as u64,
                None,
            ))
        }
        Ok(match self {
            Self::String(s) => s.capacity(),
            Self::Array(v) => {
                let mut bytes = v
                    .capacity()
                    .checked_mul(std::mem::size_of::<Self>())
                    .ok_or(RuntimeError::budget(
                        "TOML scratch bytes",
                        usize::MAX as u64,
                        None,
                    ))?;
                for child in v {
                    bytes = add(bytes, child.storage(m)?)?;
                }
                bytes
            }
            Self::Table(v) => {
                let mut bytes = v
                    .capacity()
                    .checked_mul(std::mem::size_of::<(String, Self)>())
                    .ok_or(RuntimeError::budget(
                        "TOML scratch bytes",
                        usize::MAX as u64,
                        None,
                    ))?;
                for (k, child) in v {
                    bytes = add(bytes, k.capacity())?;
                    bytes = add(bytes, child.storage(m)?)?;
                }
                bytes
            }
            _ => 0,
        })
    }
}
impl Issue {
    pub fn storage(&self, m: &mut Meter<'_>) -> Result<usize, RuntimeError> {
        m.tick()?;
        match self {
            Self::Syntax(_) => Ok(0),
            Self::Invalid(p, _) => {
                let mut bytes = p.capacity() * std::mem::size_of::<Step>();
                for step in p {
                    m.tick()?;
                    if let Step::Field(s) = step {
                        bytes = bytes.checked_add(s.capacity()).ok_or(RuntimeError::budget(
                            "TOML scratch bytes",
                            usize::MAX as u64,
                            None,
                        ))?;
                    }
                }
                Ok(bytes)
            }
        }
    }
}
pub(super) fn limit(
    resource: &'static str,
    maximum: usize,
    observed: usize,
) -> Result<(), RuntimeError> {
    if observed > maximum {
        Err(RuntimeError::budget(
            resource,
            maximum as u64,
            Some(observed as u64),
        ))
    } else {
        Ok(())
    }
}
pub(super) fn visit(
    depth: usize,
    container: bool,
    nodes: &mut usize,
    m: &mut Meter<'_>,
) -> Result<(), RuntimeError> {
    m.tick()?;
    *nodes += 1;
    limit("TOML nodes", MAX_NODES, *nodes)?;
    if container {
        limit("TOML nesting levels", MAX_DEPTH, depth)?;
    }
    Ok(())
}
pub(super) fn text(input: &str, m: &mut Meter<'_>) -> Result<String, RuntimeError> {
    limit("String bytes", m.string_bytes, input.len())?;
    m.ticks(input.len())?;
    m.reserve(input.len())?;
    let mut result = String::new();
    result
        .try_reserve_exact(input.len())
        .map_err(|_| RuntimeError::allocation("TOML text bytes", Some(input.len() as u64)))?;
    result.push_str(input);
    Ok(result)
}
pub(super) fn parser_envelope(bytes: usize) -> Result<usize, RuntimeError> {
    bytes
        .checked_add(1)
        .and_then(|n| n.checked_mul(512))
        .and_then(|n| n.checked_add(65536))
        .ok_or(RuntimeError::budget(
            "TOML parser bytes",
            usize::MAX as u64,
            None,
        ))
}
pub(super) fn temporal_kind(d: Datetime) -> usize {
    match (d.date.is_some(), d.time.is_some(), d.offset.is_some()) {
        (true, true, true) => 0,
        (true, true, false) => 1,
        (true, false, false) => 2,
        _ => 3,
    }
}
fn valid_date(d: Datetime) -> bool {
    if let Some(date) = d.date {
        let y = date.year;
        let leap = y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
        let maximum = match date.month {
            2 => {
                if leap {
                    29
                } else {
                    28
                }
            }
            4 | 6 | 9 | 11 => 30,
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            _ => return false,
        };
        if date.day == 0 || date.day > maximum {
            return false;
        }
    }
    true
}
pub(super) fn temporal(case: usize, input: &str, m: &mut Meter<'_>) -> Result<Node, RuntimeError> {
    m.ticks(input.len())?;
    Ok(match input.parse::<Datetime>() {
        Ok(d) if temporal_kind(d) == case && valid_date(d) => {
            Node::Temporal(case, d, input.ends_with("-00:00"))
        }
        _ => Node::InvalidTemporal,
    })
}
struct Convert<'a, 'b> {
    m: &'a mut Meter<'b>,
    nodes: usize,
    maximum: usize,
}
impl Convert<'_, '_> {
    fn table<'a>(
        &mut self,
        length: usize,
        entries: impl Iterator<Item = (&'a str, View<'a>)>,
        depth: usize,
    ) -> Result<Node, RuntimeError> {
        visit(depth, true, &mut self.nodes, self.m)?;
        limit("collection entries", self.maximum, length)?;
        let mut result = self.m.vector(length)?;
        for (key, value) in entries {
            let key = text(key, self.m)?;
            let value = self.node(value, depth + 1)?;
            result.push((key, value));
        }
        sort(&mut result, self.m)?;
        Ok(Node::Table(result))
    }
    fn array<'a>(
        &mut self,
        length: usize,
        entries: impl Iterator<Item = View<'a>>,
        depth: usize,
    ) -> Result<Node, RuntimeError> {
        visit(depth, true, &mut self.nodes, self.m)?;
        limit("collection entries", self.maximum, length)?;
        let mut result = self.m.vector(length)?;
        for value in entries {
            result.push(self.node(value, depth + 1)?);
        }
        Ok(Node::Array(result))
    }
    fn node(&mut self, view: View<'_>, depth: usize) -> Result<Node, RuntimeError> {
        let v = match view {
            View::Table(t) => {
                return self.table(t.len(), t.iter().map(|(k, v)| (k, View::Item(v))), depth);
            }
            View::Item(Item::Table(t)) => return self.node(View::Table(t), depth),
            View::Item(Item::ArrayOfTables(a)) => {
                return self.array(a.len(), a.iter().map(View::Table), depth);
            }
            View::Item(Item::Value(v)) | View::Value(v) => v,
            _ => return Err(RuntimeError::InvalidKind),
        };
        match v {
            Value::Array(a) => return self.array(a.len(), a.iter().map(View::Value), depth),
            Value::InlineTable(t) => {
                return self.table(t.len(), t.iter().map(|(k, v)| (k, View::Value(v))), depth);
            }
            _ => visit(depth, false, &mut self.nodes, self.m)?,
        }
        Ok(match v {
            Value::String(s) => Node::String(text(s.value(), self.m)?),
            Value::Integer(i) => Node::Integer(Some(*i.value())),
            Value::Float(f) => Node::Float(super::mathematics::canonical_float(*f.value())),
            Value::Boolean(b) => Node::Bool(*b.value()),
            Value::Datetime(d) => {
                let d = *d.value();
                if valid_date(d) {
                    Node::Temporal(
                        temporal_kind(d),
                        d,
                        v.as_datetime().is_some()
                            && match v {
                                Value::Datetime(f) => f
                                    .as_repr()
                                    .and_then(|r| r.as_raw().as_str())
                                    .is_some_and(|s| s.ends_with("-00:00")),
                                _ => false,
                            },
                    )
                } else {
                    Node::InvalidTemporal
                }
            }
            _ => return Err(RuntimeError::InvalidKind),
        })
    }
}
#[derive(Clone, Copy)]
enum View<'a> {
    Item(&'a Item),
    Value(&'a Value),
    Table(&'a toml_edit::Table),
}
const PARSER_STACK: usize = 8 * 1024 * 1024;
fn poll(m: &Meter<'_>) -> Result<(), RuntimeError> {
    if m.cancellation.is_some_and(|c| c.is_cancelled()) {
        Err(RuntimeError::TaskCancelled)
    } else {
        Ok(())
    }
}
fn backend_with(
    input: &str,
    m: &mut Meter<'_>,
    parse: impl FnOnce(&str) -> Result<toml_edit::Document, toml_edit::TomlError> + Send,
) -> Result<Result<toml_edit::Document, toml_edit::TomlError>, RuntimeError> {
    poll(m)?;
    let reservation = PARSER_STACK + 2048;
    m.reserve(reservation)?;
    poll(m)?;
    let result = std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .stack_size(PARSER_STACK)
            .spawn_scoped(scope, move || parse(input))
            .map_err(|_| {
                RuntimeError::allocation("TOML parser stack", Some(PARSER_STACK as u64))
            })?;
        worker.join().map_err(|_| RuntimeError::InvalidKind)
    })?;
    m.scratch -= reservation;
    poll(m)?;
    Ok(result)
}
pub(super) fn parse(
    input: &str,
    maximum: usize,
    m: &mut Meter<'_>,
) -> Result<Result<Node, Issue>, RuntimeError> {
    limit("TOML input bytes", MAX_BYTES, input.len())?;
    m.ticks(input.len().checked_mul(128).ok_or(RuntimeError::budget(
        "execution step",
        u64::MAX,
        None,
    ))?)?;
    if m.cancellation.is_some_and(|c| c.is_cancelled()) {
        return Err(RuntimeError::TaskCancelled);
    }
    if let Some(issue) = super::toml_guard::check_source(input, m)? {
        return Ok(Err(issue));
    }
    let envelope = parser_envelope(input.len())?;
    m.reserve(envelope)?;
    let document = match backend_with(input, m, |s| s.parse::<toml_edit::Document>())? {
        Ok(d) => d,
        Err(e) => {
            if e.message().contains("recursion limit exceeded") {
                return Err(RuntimeError::budget(
                    "TOML nesting levels",
                    MAX_DEPTH as u64,
                    None,
                ));
            }
            let mut byte = e.span().map_or(input.len(), |r| r.start).min(input.len());
            while !input.is_char_boundary(byte) {
                byte -= 1;
            }
            return Ok(Err(Issue::Syntax(input[..byte].chars().count())));
        }
    };
    if m.cancellation.is_some_and(|c| c.is_cancelled()) {
        return Err(RuntimeError::TaskCancelled);
    }
    let result = Convert {
        m,
        nodes: 0,
        maximum,
    }
    .node(View::Table(document.as_table()), 1)?;
    drop(document);
    m.scratch -= envelope;
    if let Some(issue) = validate(&result, m)? {
        return Ok(Err(issue));
    }
    Ok(Ok(result))
}
// Fallible stable index merge sort; moving entries uses the inverse permutation.
pub(super) fn sort(entries: &mut [(String, Node)], m: &mut Meter<'_>) -> Result<(), RuntimeError> {
    let n = entries.len();
    if n < 2 {
        return Ok(());
    }
    let mark = m.scratch;
    let mut order = m.vector(n)?;
    order.extend(0..n);
    let mut scratch = m.vector(n)?;
    scratch.resize(n, 0usize);
    let mut width = 1;
    while width < n {
        for start in (0..n).step_by(width * 2) {
            let middle = (start + width).min(n);
            let end = (middle + width).min(n);
            let (mut a, mut b) = (start, middle);
            for slot in &mut scratch[start..end] {
                m.tick()?;
                let left = if b == end {
                    true
                } else if a == middle {
                    false
                } else {
                    let ka = &entries[order[a]].0;
                    let kb = &entries[order[b]].0;
                    m.ticks(ka.len().min(kb.len()))?;
                    ka <= kb
                };
                *slot = if left {
                    let v = order[a];
                    a += 1;
                    v
                } else {
                    let v = order[b];
                    b += 1;
                    v
                };
            }
        }
        order.copy_from_slice(&scratch);
        width *= 2;
    }
    for (i, &old) in order.iter().enumerate() {
        scratch[old] = i;
    }
    for i in 0..n {
        while scratch[i] != i {
            m.tick()?;
            let j = scratch[i];
            entries.swap(i, j);
            scratch.swap(i, j);
        }
    }
    drop(order);
    drop(scratch);
    m.scratch = mark;
    Ok(())
}
#[derive(Clone, Copy)]
enum RefStep<'a> {
    Field(&'a str),
    Element(usize),
}
pub(super) fn validate(root: &Node, m: &mut Meter<'_>) -> Result<Option<Issue>, RuntimeError> {
    fn walk<'a>(
        node: &'a Node,
        path: &mut [RefStep<'a>; MAX_DEPTH],
        used: usize,
        m: &mut Meter<'_>,
    ) -> Result<Option<Issue>, RuntimeError> {
        m.tick()?;
        let reason = match node {
            Node::Integer(None) => Some(0),
            Node::InvalidTemporal => Some(1),
            _ => None,
        };
        if let Some(reason) = reason {
            let mut out = m.vector(used)?;
            for step in &path[..used] {
                out.push(match step {
                    RefStep::Field(s) => Step::Field(text(s, m)?),
                    RefStep::Element(i) => Step::Element(*i),
                });
            }
            return Ok(Some(Issue::Invalid(out, reason)));
        }
        match node {
            Node::Array(values) => {
                for (i, v) in values.iter().enumerate() {
                    if used >= MAX_DEPTH {
                        return Err(RuntimeError::budget(
                            "TOML nesting levels",
                            MAX_DEPTH as u64,
                            Some(used as u64 + 1),
                        ));
                    }
                    path[used] = RefStep::Element(i);
                    if let Some(e) = walk(v, path, used + 1, m)? {
                        return Ok(Some(e));
                    }
                }
            }
            Node::Table(values) => {
                for (k, v) in values {
                    if used >= MAX_DEPTH {
                        return Err(RuntimeError::budget(
                            "TOML nesting levels",
                            MAX_DEPTH as u64,
                            Some(used as u64 + 1),
                        ));
                    }
                    path[used] = RefStep::Field(k);
                    if let Some(e) = walk(v, path, used + 1, m)? {
                        return Ok(Some(e));
                    }
                }
            }
            _ => {}
        }
        Ok(None)
    }
    walk(root, &mut [RefStep::Element(0); MAX_DEPTH], 0, m)
}
struct Small {
    bytes: [u8; 384],
    length: usize,
}
impl Small {
    fn new() -> Self {
        Self {
            bytes: [0; 384],
            length: 0,
        }
    }
    fn text(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.length]).expect("formatter emits UTF-8")
    }
}
impl std::fmt::Write for Small {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let end = self.length.checked_add(s.len()).ok_or(std::fmt::Error)?;
        let to = self
            .bytes
            .get_mut(self.length..end)
            .ok_or(std::fmt::Error)?;
        to.copy_from_slice(s.as_bytes());
        self.length = end;
        Ok(())
    }
}
fn number(n: f64) -> Result<Small, RuntimeError> {
    let mut s = Small::new();
    if n.is_nan() {
        s.write_str("nan")
    } else {
        write!(s, "{n}")
    }
    .map_err(|_| RuntimeError::InvalidKind)?;
    if n.is_finite() && !s.text().contains(['.', 'e', 'E']) {
        s.write_str(".0").map_err(|_| RuntimeError::InvalidKind)?;
    }
    Ok(s)
}
fn datetime(d: Datetime, unknown: bool) -> Result<Small, RuntimeError> {
    let mut s = Small::new();
    if let Some(date) = d.date {
        write!(s, "{:04}-{:02}-{:02}", date.year, date.month, date.day)
            .map_err(|_| RuntimeError::InvalidKind)?;
    }
    if let Some(t) = d.time {
        if d.date.is_some() {
            s.write_char('T').map_err(|_| RuntimeError::InvalidKind)?;
        }
        write!(s, "{:02}:{:02}:{:02}", t.hour, t.minute, t.second)
            .map_err(|_| RuntimeError::InvalidKind)?;
        if t.nanosecond != 0 {
            let mut fraction = Small::new();
            write!(fraction, "{:09}", t.nanosecond).map_err(|_| RuntimeError::InvalidKind)?;
            s.write_char('.').map_err(|_| RuntimeError::InvalidKind)?;
            s.write_str(fraction.text().trim_end_matches('0'))
                .map_err(|_| RuntimeError::InvalidKind)?;
        }
    }
    if let Some(offset) = d.offset {
        match offset {
            toml_datetime::Offset::Custom { minutes: 0 } => {
                s.write_str(if unknown { "-00:00" } else { "Z" })
            }
            toml_datetime::Offset::Z => s.write_char('Z'),
            toml_datetime::Offset::Custom { minutes } => write!(
                s,
                "{}{:02}:{:02}",
                if minutes < 0 { '-' } else { '+' },
                minutes.abs() / 60,
                minutes.abs() % 60
            ),
        }
        .map_err(|_| RuntimeError::InvalidKind)?;
    }
    Ok(s)
}
pub(super) fn temporal_length(d: Datetime, unknown: bool) -> Result<usize, RuntimeError> {
    Ok(datetime(d, unknown)?.length)
}
pub(super) fn temporal_text(
    d: Datetime,
    unknown: bool,
    m: &mut Meter<'_>,
) -> Result<String, RuntimeError> {
    text(datetime(d, unknown)?.text(), m)
}
struct Sink<'a> {
    output: Option<&'a mut String>,
    length: usize,
}
impl Sink<'_> {
    fn put(&mut self, s: &str, m: &mut Meter<'_>) -> Result<(), RuntimeError> {
        let n = self
            .length
            .checked_add(s.len())
            .ok_or(RuntimeError::budget(
                "TOML output bytes",
                MAX_BYTES as u64,
                None,
            ))?;
        limit("TOML output bytes", MAX_BYTES, n)?;
        limit("String bytes", m.string_bytes, n)?;
        m.ticks(s.len())?;
        if let Some(out) = &mut self.output {
            out.push_str(s);
        }
        self.length = n;
        Ok(())
    }
}
fn quote(input: &str, s: &mut Sink<'_>, m: &mut Meter<'_>) -> Result<(), RuntimeError> {
    s.put("\"", m)?;
    for c in input.chars() {
        m.tick()?;
        match c {
            '"' => s.put("\\\"", m)?,
            '\\' => s.put("\\\\", m)?,
            '\n' => s.put("\\n", m)?,
            '\r' => s.put("\\r", m)?,
            '\t' => s.put("\\t", m)?,
            '\u{8}' => s.put("\\b", m)?,
            '\u{c}' => s.put("\\f", m)?,
            c if c < ' ' || c == '\u{7f}' => {
                let mut b = Small::new();
                write!(b, "\\u{:04X}", c as u32).map_err(|_| RuntimeError::InvalidKind)?;
                s.put(b.text(), m)?;
            }
            c => s.put(c.encode_utf8(&mut [0; 4]), m)?,
        }
    }
    s.put("\"", m)
}
fn write_node(node: &Node, s: &mut Sink<'_>, m: &mut Meter<'_>) -> Result<(), RuntimeError> {
    m.tick()?;
    match node {
        Node::String(v) => quote(v, s, m),
        Node::Integer(Some(v)) => {
            let mut b = Small::new();
            write!(b, "{v}").map_err(|_| RuntimeError::InvalidKind)?;
            s.put(b.text(), m)
        }
        Node::Float(v) => s.put(number(*v)?.text(), m),
        Node::Bool(v) => s.put(if *v { "true" } else { "false" }, m),
        Node::Temporal(_, v, unknown) => s.put(datetime(*v, *unknown)?.text(), m),
        Node::Array(values) => {
            s.put("[", m)?;
            for (i, v) in values.iter().enumerate() {
                if i > 0 {
                    s.put(", ", m)?;
                }
                write_node(v, s, m)?;
            }
            s.put("]", m)
        }
        Node::Table(values) => {
            s.put("{", m)?;
            for (i, (k, v)) in values.iter().enumerate() {
                if i > 0 {
                    s.put(", ", m)?;
                }
                quote(k, s, m)?;
                s.put(" = ", m)?;
                write_node(v, s, m)?;
            }
            s.put("}", m)
        }
        _ => Err(RuntimeError::InvalidKind),
    }
}
fn document(node: &Node, s: &mut Sink<'_>, m: &mut Meter<'_>) -> Result<(), RuntimeError> {
    let Node::Table(values) = node else {
        return Err(RuntimeError::InvalidKind);
    };
    for (k, v) in values {
        m.tick()?;
        quote(k, s, m)?;
        s.put(" = ", m)?;
        write_node(v, s, m)?;
        s.put("\n", m)?;
    }
    Ok(())
}
pub(super) fn size(node: &Node, m: &mut Meter<'_>) -> Result<usize, RuntimeError> {
    let mut s = Sink {
        output: None,
        length: 0,
    };
    document(node, &mut s, m)?;
    Ok(s.length)
}
pub(super) fn render(
    node: &Node,
    length: usize,
    m: &mut Meter<'_>,
) -> Result<String, RuntimeError> {
    m.reserve(length)?;
    let mut out = String::new();
    out.try_reserve_exact(length)
        .map_err(|_| RuntimeError::allocation("TOML output bytes", Some(length as u64)))?;
    let mut s = Sink {
        output: Some(&mut out),
        length: 0,
    };
    document(node, &mut s, m)?;
    if s.length != length {
        return Err(RuntimeError::InvalidKind);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn meter(s: &mut u64) -> Meter<'_> {
        Meter {
            steps: s,
            maximum_steps: None,
            available: usize::MAX,
            scratch: 0,
            string_bytes: usize::MAX,
            cancellation: None,
        }
    }
    fn canonical(input: &str) -> Result<String, RuntimeError> {
        let mut s = 0;
        let mut m = meter(&mut s);
        let n = parse(input, usize::MAX, &mut m)?.map_err(|_| RuntimeError::InvalidKind)?;
        let size = size(&n, &mut m)?;
        render(&n, size, &mut m)
    }
    #[test]
    fn toml_independent_corpus_and_exact_temporal_normalization() {
        let f: serde_json::Value = serde_json::from_str(include_str!(
            "../../rava-compiler/tests/fixtures/standard-toml.json"
        ))
        .unwrap();
        for row in f["cases"].as_array().unwrap() {
            let wire = row["wire"].as_str().unwrap();
            let expected = row["canonical"].as_str().unwrap();
            assert_eq!(canonical(wire).unwrap(), expected, "{wire}");
            assert_eq!(canonical(expected).unwrap(), expected);
        }
        for wire in f["invalid"].as_array().unwrap() {
            let mut steps = 0;
            let mut m = meter(&mut steps);
            assert!(
                matches!(
                    parse(wire.as_str().unwrap(), usize::MAX, &mut m).unwrap(),
                    Err(Issue::Syntax(_))
                ),
                "{wire}"
            );
        }
    }
    #[test]
    fn toml_combined_depth_is_refused_before_backend_even_when_truncated() {
        let key = vec!["a"; 127].join(".");
        let mut wire = "x=".to_string();
        for _ in 0..127 {
            wire.push('{');
            wire.push_str(&key);
            wire.push('=');
        }
        wire.push('0');
        wire.push_str(&"}".repeat(127));
        for suffix in ["", "\nx=", "\nlate=\""] {
            let source = format!("{wire}{suffix}");
            let mut steps = 0;
            let mut m = meter(&mut steps);
            assert!(matches!(
                parse(&source, usize::MAX, &mut m),
                Err(RuntimeError::Limit(crate::ResourceLimit {
                    resource: "TOML nesting levels",
                    ..
                }))
            ));
            assert_eq!(m.scratch, 0);
        }
        for missing in [1, 64, 127] {
            let mut steps = 0;
            let mut m = meter(&mut steps);
            assert!(matches!(
                parse(&wire[..wire.len() - missing], usize::MAX, &mut m),
                Err(RuntimeError::Limit(_))
            ));
            assert_eq!(m.scratch, 0);
        }
    }
    #[test]
    fn toml_depth_and_node_limits_include_implicit_and_explicit_containers() {
        for count in [126, 127, 128] {
            let source = format!("x={}0{}", "[".repeat(count), "]".repeat(count));
            let mut steps = 0;
            let mut m = meter(&mut steps);
            let result = parse(&source, usize::MAX, &mut m);
            assert_eq!(result.is_ok(), count <= 127, "{count}: {result:?}");
        }
        let key = vec!["a"; 127].join(".");
        assert!(canonical(&format!("[{key}]\nx=1")).is_ok());
        for count in [MAX_NODES - 2, MAX_NODES - 1] {
            let wire = format!("x=[{}]", "0,".repeat(count));
            let mut steps = 0;
            let mut m = meter(&mut steps);
            let result = parse(&wire, usize::MAX, &mut m);
            assert_eq!(result.is_ok(), count == MAX_NODES - 2);
        }
        let mut steps = 0;
        let mut m = meter(&mut steps);
        assert!(parse("a=[1,2]\nb=[3,4]", 2, &mut m).unwrap().is_ok());
    }
    #[test]
    fn toml_guard_keeps_quoted_text_comments_and_key_paths_distinct() {
        for wire in [
            "x='[ { a.b= ] }'",
            "\"a.b\"=[{\"c.d\"=1}]",
            "x=\"\"\"\n[{a.b=\\\"}\\\"]\n\"\"\"",
            "x='''[{'a.b'=}]'''",
            "# [[[{{{\nx=0",
            "[[a.b]]\nx=[1,2]\n[[a.b]]\nx=[]",
        ] {
            assert!(canonical(wire).is_ok(), "{wire}");
        }
        for wire in ["x=1e9999", "x=-1e9999", "x=-1e9_999"] {
            let mut steps = 0;
            let mut m = meter(&mut steps);
            assert!(matches!(
                parse(wire, usize::MAX, &mut m).unwrap(),
                Err(Issue::Syntax(2))
            ));
        }
        let mut steps = 0;
        let mut m = meter(&mut steps);
        assert!(matches!(
            parse("\u{feff}x=1", usize::MAX, &mut m).unwrap(),
            Err(Issue::Syntax(0))
        ));
    }
    #[test]
    fn toml_precise_invalid_temporal_and_integer_paths() {
        let mut steps = 0;
        let mut m = meter(&mut steps);
        let result = parse("[a]\nb=[2025-02-29]", usize::MAX, &mut m).unwrap();
        assert!(
            matches!(result,Err(Issue::Invalid(ref p,1))if p==&[Step::Field("a".into()),Step::Field("b".into()),Step::Element(0)])
        );
        let tree = Node::Table(vec![("x".into(), Node::Array(vec![Node::Integer(None)]))]);
        let mut m = meter(&mut steps);
        assert_eq!(
            validate(&tree, &mut m).unwrap(),
            Some(Issue::Invalid(
                vec![Step::Field("x".into()), Step::Element(0)],
                0
            ))
        );
        for (case, text) in [
            (2, "2025-02-29"),
            (2, "12:00:00"),
            (0, "2000-01-01T00:00:00+01:60"),
        ] {
            let mut m = meter(&mut steps);
            assert!(matches!(
                temporal(case, text, &mut m).unwrap(),
                Node::InvalidTemporal
            ));
        }
    }
    #[test]
    fn toml_exact_scratch_output_cancellation_and_size_overflow() {
        let input = "x=\"abc\"";
        let mut steps = 0;
        let mut m = meter(&mut steps);
        m.available = parser_envelope(input.len()).unwrap() - 1;
        assert!(matches!(
            parse(input, 10, &mut m),
            Err(RuntimeError::Limit(_))
        ));
        let mut steps = 0;
        let mut m = meter(&mut steps);
        let tree = parse(input, 10, &mut m).unwrap().unwrap();
        let bytes = size(&tree, &mut m).unwrap();
        for bound in [bytes - 1, bytes] {
            let mut m = meter(&mut steps);
            m.string_bytes = bound;
            assert_eq!(size(&tree, &mut m).is_ok(), bound == bytes);
        }
        let cancellation = rava_host::transport::Cancellation::default();
        cancellation.cancel();
        let mut m = meter(&mut steps);
        m.cancellation = Some(&cancellation);
        assert!(matches!(
            parse("", 10, &mut m),
            Err(RuntimeError::TaskCancelled)
        ));
        assert!(parser_envelope(usize::MAX).is_err());
        let huge = " ".repeat(MAX_BYTES + 1);
        let mut m = meter(&mut steps);
        assert!(matches!(
            parse(&huge, 10, &mut m),
            Err(RuntimeError::Limit(crate::ResourceLimit {
                resource: "TOML input bytes",
                ..
            }))
        ));
    }
}

#[cfg(test)]
mod guard_review_tests {
    use super::*;
    fn meter(s: &mut u64) -> Meter<'_> {
        Meter {
            steps: s,
            maximum_steps: None,
            available: usize::MAX,
            scratch: 0,
            string_bytes: usize::MAX,
            cancellation: None,
        }
    }
    #[test]
    fn toml_existing_array_tables_cannot_bypass_combined_depth_guard() {
        let mut source = String::new();
        for n in 1..=125 {
            source.push_str(&format!("[[r.{}]]\n", vec!["a"; n].join(".")));
        }
        source.push_str(&format!(
            "[r]\n{}.x.y = [[[[0]]]]",
            vec!["a"; 125].join(".")
        ));
        for suffix in ["", "\nlate=", "\nlate=\""] {
            let mut steps = 0;
            let mut m = meter(&mut steps);
            assert!(matches!(
                parse(&format!("{source}{suffix}"), usize::MAX, &mut m),
                Err(RuntimeError::Limit(crate::ResourceLimit {
                    resource: "TOML nesting levels",
                    ..
                }))
            ));
            assert_eq!(m.scratch, 0);
        }
    }
    #[test]
    fn toml_cancellation_brackets_success_syntax_and_recursion_results() {
        for input in [
            "x=1",
            "late=\"",
            &format!("x={}0{}", "[".repeat(128), "]".repeat(128)),
        ] {
            let cancel = rava_host::transport::Cancellation::default();
            let mut steps = 0;
            let mut m = meter(&mut steps);
            m.cancellation = Some(&cancel);
            let result = backend_with(input, &mut m, |s| {
                let result = s.parse();
                cancel.cancel();
                result
            });
            assert!(matches!(result, Err(RuntimeError::TaskCancelled)));
        }
        let cancel = rava_host::transport::Cancellation::default();
        cancel.cancel();
        let mut steps = 0;
        let mut m = meter(&mut steps);
        m.cancellation = Some(&cancel);
        assert!(matches!(
            backend_with("x=1", &mut m, |_| panic!("cancelled backend invoked")),
            Err(RuntimeError::TaskCancelled)
        ));
    }
    #[test]
    fn toml_guard_polls_long_lexical_units() {
        let units = [
            format!("x=\"{}\"", "a".repeat(131072)),
            format!("#{}", "a".repeat(131072)),
            format!("[\"{}\"]", "a".repeat(131072)),
            format!("x={}e0", "1".repeat(131072)),
        ];
        for input in units {
            let cancel = rava_host::transport::Cancellation::default();
            cancel.cancel();
            let mut steps = 0;
            let mut m = meter(&mut steps);
            m.cancellation = Some(&cancel);
            assert!(matches!(
                super::super::toml_guard::check_source(&input, &mut m),
                Err(RuntimeError::TaskCancelled)
            ));
        }
    }
}
#[cfg(test)]
mod admission_review_tests {
    use super::*;
    fn meter(s: &mut u64) -> Meter<'_> {
        Meter {
            steps: s,
            maximum_steps: None,
            available: usize::MAX,
            scratch: 0,
            string_bytes: usize::MAX,
            cancellation: None,
        }
    }
    #[test]
    fn toml_exact_combined_parser_envelope_and_stack_admission() {
        let source = "x=1";
        let required = parser_envelope(source.len()).unwrap() + PARSER_STACK + 2048;
        for available in [required - 1, required] {
            let mut steps = 0;
            let mut m = meter(&mut steps);
            m.available = available;
            let result = parse(source, 10, &mut m);
            assert_eq!(result.is_ok(), available == required, "{result:?}");
        }
    }
    #[test]
    fn toml_deep_wide_storage_accounting_is_linear_metered_and_cancellable() {
        let mut node = Node::Array((0..10000).map(|i| Node::Integer(Some(i))).collect());
        for _ in 0..126 {
            node = Node::Array(vec![node]);
        }
        let node = Node::Table(vec![("x".into(), node)]);
        let count = 10128;
        for maximum in [count - 1, count] {
            let mut steps = 0;
            let mut m = meter(&mut steps);
            m.maximum_steps = Some(maximum);
            let result = node.storage(&mut m);
            assert_eq!(result.is_ok(), maximum == count);
            assert_eq!(steps, maximum);
        }
        let cancellation = rava_host::transport::Cancellation::default();
        cancellation.cancel();
        let mut steps = crate::budgets::CANCELLATION_POLL_TICKS - 10;
        let mut m = meter(&mut steps);
        m.cancellation = Some(&cancellation);
        assert!(matches!(
            node.storage(&mut m),
            Err(RuntimeError::TaskCancelled)
        ));
    }
}
