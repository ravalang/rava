//! Constant-space structural guard before the pinned TOML parser allocates a tree.
use super::{
    RuntimeError,
    string_unicode::Meter,
    toml_codec::{Issue, MAX_DEPTH},
};
const GUARD_DEPTH: usize = MAX_DEPTH * 2;
#[derive(Clone, Copy)]
struct Frame {
    base: usize,
    parts: usize,
    value: usize,
    key: bool,
    array: bool,
}
impl Frame {
    const ROOT: Self = Self {
        base: 1,
        parts: 1,
        value: 1,
        key: true,
        array: false,
    };
}
fn check(depth: usize) -> Result<(), RuntimeError> {
    if depth > GUARD_DEPTH {
        Err(RuntimeError::budget(
            "TOML nesting levels",
            MAX_DEPTH as u64,
            None,
        ))
    } else {
        Ok(())
    }
}
fn quoted(bytes: &[u8], mut i: usize, m: &mut Meter<'_>) -> Result<usize, RuntimeError> {
    let q = bytes[i];
    let triple = bytes.get(i..i + 3).is_some_and(|s| s == [q, q, q]);
    i += if triple { 3 } else { 1 };
    while i < bytes.len() {
        m.tick()?;
        if q == b'"' && bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] == q {
            if !triple {
                return Ok(i + 1);
            }
            let mut end = i;
            while bytes.get(end) == Some(&q) {
                m.tick()?;
                end += 1;
            }
            if end - i >= 3 {
                return Ok(end);
            }
            i = end;
        } else {
            i += 1;
        }
    }
    Ok(i)
}
fn overflow(token: &str, m: &mut Meter<'_>) -> Result<bool, RuntimeError> {
    if !token.contains(['.', 'e', 'E']) {
        return Ok(false);
    }
    if !token.contains('_') {
        return Ok(token.parse::<f64>().is_ok_and(f64::is_infinite));
    }
    let mark = m.scratch;
    m.reserve(token.len())?;
    let mut compact = String::new();
    compact
        .try_reserve_exact(token.len())
        .map_err(|_| RuntimeError::allocation("TOML numeric spelling", Some(token.len() as u64)))?;
    compact.extend(token.chars().filter(|c| *c != '_'));
    let result = compact.parse::<f64>().is_ok_and(f64::is_infinite);
    drop(compact);
    m.scratch = mark;
    Ok(result)
}
pub(super) fn check_source(input: &str, m: &mut Meter<'_>) -> Result<Option<Issue>, RuntimeError> {
    if input.starts_with('\u{feff}') {
        return Ok(Some(Issue::Syntax(0)));
    }
    let b = input.as_bytes();
    let mut frames = [Frame::ROOT; GUARD_DEPTH + 1];
    let mut top = 0;
    let mut i = 0;
    while i < b.len() {
        m.tick()?;
        match b[i] {
            b'"' | b'\'' => i = quoted(b, i, m)?,
            b'#' => {
                while i < b.len() && b[i] != b'\n' {
                    m.tick()?;
                    i += 1;
                }
            }
            b'[' if top == 0 && frames[0].key => {
                let array = b.get(i + 1) == Some(&b'[');
                i += if array { 2 } else { 1 };
                let mut parts = 1;
                while i < b.len() && b[i] != b']' {
                    m.tick()?;
                    match b[i] {
                        b'"' | b'\'' => i = quoted(b, i, m)?,
                        b'.' => {
                            parts += 1;
                            check(1 + parts * 2)?;
                            i += 1;
                        }
                        _ => i += 1,
                    }
                }
                if i < b.len() {
                    i += 1;
                    if array && b.get(i) == Some(&b']') {
                        i += 1;
                    }
                }
                let base = 1 + parts * 2;
                check(base)?;
                frames[0] = Frame {
                    base,
                    value: base,
                    ..Frame::ROOT
                };
            }
            b'.' if frames[top].key => {
                frames[top].parts += 1;
                check(frames[top].base + 2 * (frames[top].parts - 1))?;
                i += 1;
            }
            b'=' => {
                let f = &mut frames[top];
                f.value = f.base + 2 * (f.parts - 1);
                check(f.value)?;
                f.key = false;
                i += 1;
            }
            b'{' | b'[' => {
                let depth = frames[top].value + 1;
                check(depth)?;
                if top == GUARD_DEPTH {
                    return Err(RuntimeError::budget(
                        "TOML nesting levels",
                        MAX_DEPTH as u64,
                        None,
                    ));
                }
                top += 1;
                frames[top] = Frame {
                    base: depth,
                    parts: 1,
                    value: depth,
                    key: b[i] == b'{',
                    array: b[i] == b'[',
                };
                i += 1;
            }
            b'}' | b']' => {
                top = top.saturating_sub(1);
                i += 1;
            }
            b',' => {
                let f = &mut frames[top];
                f.key = !f.array;
                f.parts = 1;
                f.value = f.base;
                i += 1;
            }
            b'\n' | b'\r' if top == 0 => {
                frames[0].key = true;
                frames[0].parts = 1;
                frames[0].value = frames[0].base;
                i += 1;
            }
            c if !frames[top].key && (c.is_ascii_digit() || c == b'-' || c == b'+') => {
                let start = i;
                while i < b.len()
                    && !matches!(
                        b[i],
                        b' ' | b'\t' | b'\r' | b'\n' | b',' | b']' | b'}' | b'#' | b'[' | b'{'
                    )
                {
                    m.tick()?;
                    i += 1;
                }
                if overflow(&input[start..i], m)? {
                    return Ok(Some(Issue::Syntax(input[..start].chars().count())));
                }
            }
            _ => i += 1,
        }
    }
    Ok(None)
}
