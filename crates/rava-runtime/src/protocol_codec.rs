//! Strict positioned codecs and the pinned URL adapter.
use super::{RuntimeError, string_unicode::Meter};
use std::cell::Cell;
use url::{ParseError, SyntaxViolation, Url};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Issue {
    Url(usize, Option<usize>),
    Relative,
    Opaque,
    Escape(usize),
    Utf8(usize),
}
pub(super) fn size(length: usize, meter: &Meter<'_>) -> Result<(), RuntimeError> {
    if length > meter.string_bytes {
        Err(RuntimeError::budget(
            "String bytes",
            meter.string_bytes as u64,
            Some(length as u64),
        ))
    } else {
        Ok(())
    }
}
pub(super) fn buffer(length: usize, meter: &mut Meter<'_>) -> Result<String, RuntimeError> {
    size(length, meter)?;
    Ok(String::from_utf8(meter.vector::<u8>(length)?).unwrap())
}
pub(super) fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
fn unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-._~".contains(&b)
}
fn encoded(b: u8, set: usize) -> bool {
    match set {
        0 => !unreserved(b),
        1 => !(0x21..=0x7e).contains(&b) || b"\"<>`#?{}/%\\".contains(&b),
        2 => !(0x21..=0x7e).contains(&b) || b"\"#<>'%\\".contains(&b),
        3 => !(0x21..=0x7e).contains(&b) || b"\"<>`%\\".contains(&b),
        4 => !(b.is_ascii_alphanumeric() || b"*-._ ".contains(&b)),
        _ => unreachable!(),
    }
}
pub(super) fn encoded_length(
    bytes: &[u8],
    set: usize,
    meter: &mut Meter<'_>,
) -> Result<usize, RuntimeError> {
    encoded_length_with_prefix(bytes, set, 0, meter)
}
pub(super) fn encoded_length_with_prefix(
    bytes: &[u8],
    set: usize,
    mut length: usize,
    meter: &mut Meter<'_>,
) -> Result<usize, RuntimeError> {
    let minimum = length.checked_add(bytes.len()).ok_or(RuntimeError::budget(
        "String bytes",
        meter.string_bytes as u64,
        None,
    ))?;
    size(minimum, meter)?;
    for &b in bytes {
        meter.tick()?;
        length = length
            .checked_add(if encoded(b, set) { 3 } else { 1 })
            .ok_or(RuntimeError::budget(
                "String bytes",
                meter.string_bytes as u64,
                None,
            ))?;
        size(length, meter)?;
    }
    Ok(length)
}
pub(super) fn encode_into(
    bytes: &[u8],
    set: usize,
    output: &mut String,
    meter: &mut Meter<'_>,
) -> Result<(), RuntimeError> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &b in bytes {
        meter.tick()?;
        if encoded(b, set) {
            meter.ticks(3)?;
            output.push('%');
            output.push(HEX[(b >> 4) as usize] as char);
            output.push(HEX[(b & 15) as usize] as char);
        } else {
            meter.tick()?;
            output.push(if set == 4 && b == b' ' {
                '+'
            } else {
                b as char
            });
        }
    }
    Ok(())
}
pub(super) fn encode(
    bytes: &[u8],
    set: usize,
    meter: &mut Meter<'_>,
) -> Result<String, RuntimeError> {
    let n = encoded_length(bytes, set, meter)?;
    let mut s = buffer(n, meter)?;
    encode_into(bytes, set, &mut s, meter)?;
    Ok(s)
}
pub(super) fn decode(
    input: &str,
    form: bool,
    meter: &mut Meter<'_>,
) -> Result<Result<Vec<u8>, Issue>, RuntimeError> {
    let mut bytes = meter.vector(input.len())?;
    let mut chars = input.chars().enumerate();
    while let Some((at, c)) = chars.next() {
        meter.ticks(c.len_utf8())?;
        if c == '%' {
            let a = chars.next();
            let b = chars.next();
            meter.ticks(a.map_or(0, |(_, c)| c.len_utf8()) + b.map_or(0, |(_, c)| c.len_utf8()))?;
            let Some(x) = a.and_then(|(_, c)| if c.is_ascii() { hex(c as u8) } else { None })
            else {
                return Ok(Err(Issue::Escape(at)));
            };
            let Some(y) = b.and_then(|(_, c)| if c.is_ascii() { hex(c as u8) } else { None })
            else {
                return Ok(Err(Issue::Escape(at)));
            };
            meter.tick()?;
            bytes.push(x * 16 + y);
        } else if form && c == '+' {
            meter.tick()?;
            bytes.push(b' ')
        } else {
            let mut temp = [0; 4];
            let text = c.encode_utf8(&mut temp);
            meter.ticks(text.len())?;
            bytes.extend_from_slice(text.as_bytes());
        }
    }
    Ok(Ok(bytes))
}
pub(super) fn decode_text(
    input: &str,
    form: bool,
    meter: &mut Meter<'_>,
) -> Result<Result<String, Issue>, RuntimeError> {
    let mut bytes = meter.vector(input.len())?;
    let mut chars = input.chars().enumerate();
    let (mut pending, mut origin, mut lower, mut upper) = (0, 0, 0x80, 0xbf);
    while let Some((at, c)) = chars.next() {
        meter.ticks(c.len_utf8())?;
        let mut temp = [0; 4];
        let chunk = if c == '%' {
            let a = chars.next();
            let b = chars.next();
            meter.ticks(a.map_or(0, |(_, c)| c.len_utf8()) + b.map_or(0, |(_, c)| c.len_utf8()))?;
            let pair = a
                .and_then(|(_, c)| if c.is_ascii() { hex(c as u8) } else { None })
                .zip(b.and_then(|(_, c)| if c.is_ascii() { hex(c as u8) } else { None }));
            let Some((a, b)) = pair else {
                return Ok(Err(if pending != 0 {
                    Issue::Utf8(origin)
                } else {
                    Issue::Escape(at)
                }));
            };
            temp[0] = a * 16 + b;
            &temp[..1]
        } else if form && c == '+' {
            temp[0] = b' ';
            &temp[..1]
        } else {
            c.encode_utf8(&mut temp).as_bytes()
        };
        for &byte in chunk {
            meter.tick()?;
            if pending != 0 {
                if !(lower..=upper).contains(&byte) {
                    return Ok(Err(Issue::Utf8(origin)));
                }
                pending -= 1;
                lower = 0x80;
                upper = 0xbf;
            } else if byte >= 0x80 {
                origin = at;
                match byte {
                    0xc2..=0xdf => pending = 1,
                    0xe0 => {
                        pending = 2;
                        lower = 0xa0
                    }
                    0xe1..=0xec | 0xee..=0xef => pending = 2,
                    0xed => {
                        pending = 2;
                        upper = 0x9f
                    }
                    0xf0 => {
                        pending = 3;
                        lower = 0x90
                    }
                    0xf1..=0xf3 => pending = 3,
                    0xf4 => {
                        pending = 3;
                        upper = 0x8f
                    }
                    _ => return Ok(Err(Issue::Utf8(at))),
                }
            }
            bytes.push(byte);
        }
    }
    if pending != 0 {
        return Ok(Err(Issue::Utf8(origin)));
    }
    size(bytes.len(), meter)?;
    Ok(Ok(
        String::from_utf8(bytes).map_err(|_| RuntimeError::InvalidKind)?
    ))
}
pub(super) fn special(s: &str) -> bool {
    matches!(s, "http" | "https" | "ws" | "wss" | "ftp")
}
fn scheme(input: &str) -> Option<&str> {
    let (s, _) = input.split_once(':')?;
    if s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    {
        Some(s)
    } else {
        None
    }
}
fn prescan(input: &str, meter: &mut Meter<'_>) -> Result<Option<Issue>, RuntimeError> {
    for (at, (byte, c)) in input.char_indices().enumerate() {
        meter.ticks(c.len_utf8())?;
        if c <= ' ' || c == '\u{7f}' || "\"<>\\".contains(c) {
            return Ok(Some(Issue::Url(0, Some(at))));
        }
        if c == '%'
            && !(input
                .as_bytes()
                .get(byte + 1)
                .and_then(|b| hex(*b))
                .is_some()
                && input
                    .as_bytes()
                    .get(byte + 2)
                    .and_then(|b| hex(*b))
                    .is_some())
        {
            return Ok(Some(Issue::Url(1, Some(at))));
        }
    }
    Ok(None)
}
fn error(e: ParseError) -> Issue {
    Issue::Url(
        match e {
            ParseError::EmptyHost => 3,
            ParseError::InvalidIpv4Address => 6,
            ParseError::InvalidIpv6Address => 7,
            ParseError::InvalidPort => 8,
            ParseError::RelativeUrlWithoutBase => return Issue::Relative,
            ParseError::RelativeUrlWithCannotBeABaseBase => return Issue::Opaque,
            _ => 5,
        },
        None,
    )
}
fn dns(host: &str) -> bool {
    let text = host.strip_suffix('.').unwrap_or(host);
    !text.is_empty() && text.len() <= 253 && text.split('.').all(|p| !p.is_empty() && p.len() <= 63)
}
/// The admitted envelope includes old/new parser buffers and bounded IDNA arrays.
pub(super) fn parser_admission(bytes: usize, authority: usize) -> Result<usize, RuntimeError> {
    bytes
        .checked_mul(24)
        .and_then(|n| authority.checked_mul(256).and_then(|a| n.checked_add(a)))
        .and_then(|n| n.checked_add(32768))
        .ok_or(RuntimeError::InvalidKind)
}
pub(super) fn parse(
    input: &str,
    base: Option<&str>,
    meter: &mut Meter<'_>,
) -> Result<Result<Url, Issue>, RuntimeError> {
    if let Some(e) = prescan(input, meter)? {
        return Ok(Err(e));
    }
    let supplied_scheme = scheme(input);
    let rest = supplied_scheme.map_or(input, |s| &input[s.len() + 1..]);
    let authority = rest
        .strip_prefix("//")
        .map(|a| a.split(['/', '?', '#']).next().unwrap());
    if let Some(a) = authority {
        meter.ticks(a.len())?;
    }
    let h = authority.map_or(0, |s| s.chars().count());
    if h > 1024 {
        return Ok(Err(Issue::Url(4, None)));
    }
    if supplied_scheme.is_some_and(|s| s.eq_ignore_ascii_case("file")) {
        return Ok(Err(Issue::Url(10, None)));
    }
    if supplied_scheme.is_none() && base.is_none() {
        return Ok(Err(Issue::Relative));
    }
    meter.reserve(parser_admission(input.len() + base.map_or(0, str::len), h)?)?;
    if let Some(b) = base {
        meter.ticks(b.len())?;
    }
    if meter.cancellation.is_some_and(|c| c.is_cancelled()) {
        return Err(RuntimeError::TaskCancelled);
    }
    let parsed_base = base
        .map(Url::parse)
        .transpose()
        .map_err(|_| RuntimeError::InvalidKind)?;
    if meter.cancellation.is_some_and(|c| c.is_cancelled()) {
        return Err(RuntimeError::TaskCancelled);
    }
    if parsed_base.as_ref().is_some_and(Url::cannot_be_a_base)
        && supplied_scheme.is_none()
        && !input.starts_with('#')
    {
        return Ok(Err(Issue::Opaque));
    }
    let absolute_special = supplied_scheme.is_some_and(|s| {
        ["http", "https", "ws", "wss", "ftp"]
            .iter()
            .any(|v| s.eq_ignore_ascii_case(v))
    }) && !parsed_base
        .as_ref()
        .is_some_and(|b| supplied_scheme.unwrap().eq_ignore_ascii_case(b.scheme()));
    let special_base = parsed_base.as_ref().is_some_and(|b| special(b.scheme()));
    let supplied_special = supplied_scheme.is_some_and(|s| {
        ["http", "https", "ws", "wss", "ftp"]
            .iter()
            .any(|v| s.eq_ignore_ascii_case(v))
    });
    if rest.starts_with("///") && (supplied_special || supplied_scheme.is_none() && special_base) {
        return Ok(Err(Issue::Url(2, None)));
    }
    if absolute_special && (!rest.starts_with("//") || rest.starts_with("///")) {
        return Ok(Err(Issue::Url(2, None)));
    }
    if let Some(a) = authority {
        if a.contains('@') {
            return Ok(Err(Issue::Url(9, None)));
        }
        meter.ticks(a.len() * 3)?;
        if !a.is_ascii()
            || a.contains('%')
            || a.split('.')
                .any(|s| s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("xn--")))
        {
            meter.ticks(h * h)?;
        }
        // Validate the host before the port, even when both are malformed.
        let host = if a.starts_with('[') {
            a.find(']').map_or(a, |end| &a[..end + 1])
        } else {
            a.split(':').next().unwrap()
        };
        let is_special = supplied_scheme.map_or_else(
            || parsed_base.as_ref().is_some_and(|b| special(b.scheme())),
            |s| {
                ["http", "https", "ws", "wss", "ftp"]
                    .iter()
                    .any(|v| s.eq_ignore_ascii_case(v))
            },
        );
        if is_special {
            if host.is_empty() {
                return Ok(Err(Issue::Url(3, None)));
            }
            meter.ticks(host.len())?;
            let parsed = url::Host::parse(host);
            if meter.cancellation.is_some_and(|c| c.is_cancelled()) {
                return Err(RuntimeError::TaskCancelled);
            }
            match parsed {
                Ok(url::Host::Domain(d)) if !dns(&d) => return Ok(Err(Issue::Url(5, None))),
                Err(e) => return Ok(Err(error(e))),
                _ => {}
            }
        }
    }
    let violation = Cell::new(None);
    let callback = |v| {
        let e = match v {
            SyntaxViolation::ExpectedDoubleSlash => Some(Issue::Url(2, None)),
            SyntaxViolation::EmbeddedCredentials | SyntaxViolation::UnencodedAtSign => {
                Some(Issue::Url(9, None))
            }
            _ => None,
        };
        if violation.get().is_none() {
            violation.set(e)
        }
    };
    meter.ticks(input.len())?;
    let result = Url::options()
        .base_url(parsed_base.as_ref())
        .syntax_violation_callback(Some(&callback))
        .parse(input);
    if meter.cancellation.is_some_and(|c| c.is_cancelled()) {
        return Err(RuntimeError::TaskCancelled);
    }
    if let Some(e) = violation.get() {
        return Ok(Err(e));
    }
    let result = match result {
        Ok(u) => u,
        Err(ParseError::Overflow) => {
            return Err(RuntimeError::budget(
                "URL parser bytes",
                u32::MAX as u64,
                None,
            ));
        }
        Err(e) => return Ok(Err(error(e))),
    };
    if special(result.scheme()) && result.domain().is_some_and(|s| !dns(s)) {
        return Ok(Err(Issue::Url(5, None)));
    }
    if result.has_authority() {
        let end = result[url::Position::BeforeHost..url::Position::AfterPort]
            .chars()
            .count();
        if end > 1024 {
            return Ok(Err(Issue::Url(4, None)));
        }
    }
    size(result.as_str().len(), meter)?;
    Ok(Ok(result))
}
pub(super) fn tchar(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}
pub(super) fn name_issue(s: &str, meter: &mut Meter<'_>) -> Result<Option<usize>, RuntimeError> {
    if s.is_empty() {
        return Ok(Some(0));
    }
    for (at, c) in s.chars().enumerate() {
        meter.ticks(c.len_utf8())?;
        if !tchar(c) {
            return Ok(Some(at));
        }
    }
    Ok(None)
}
pub(super) fn header_issue(s: &str, meter: &mut Meter<'_>) -> Result<Option<usize>, RuntimeError> {
    for (at, (byte, c)) in s.char_indices().enumerate() {
        meter.ticks(c.len_utf8())?;
        if !(c == '\t' || (' '..='~').contains(&c))
            || (at == 0 || byte + c.len_utf8() == s.len()) && (c == ' ' || c == '\t')
        {
            return Ok(Some(at));
        }
    }
    Ok(None)
}
pub(super) fn cookie_issue(s: &str, meter: &mut Meter<'_>) -> Result<Option<usize>, RuntimeError> {
    let quoted = s.starts_with('"');
    let mut count = 0;
    for (at, (byte, c)) in s.char_indices().enumerate() {
        count = at + 1;
        meter.ticks(c.len_utf8())?;
        if quoted && at == 0 {
            continue;
        }
        if quoted && byte + c.len_utf8() == s.len() && c == '"' {
            continue;
        }
        if !matches!(c as u32,0x21|0x23..=0x2b|0x2d..=0x3a|0x3c..=0x5b|0x5d..=0x7e) {
            return Ok(Some(at));
        }
    }
    if quoted && (count < 2 || !s.ends_with('"')) {
        return Ok(Some(count));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn metered<T>(f: impl FnOnce(&mut Meter<'_>) -> T) -> T {
        let mut steps = 0;
        let mut m = Meter {
            steps: &mut steps,
            maximum_steps: None,
            available: 64 * 1024 * 1024,
            scratch: 0,
            string_bytes: 1024 * 1024,
            cancellation: None,
        };
        f(&mut m)
    }
    #[test]
    fn protocol_all_octets_round_trip_in_every_encode_set() {
        let bytes: Vec<u8> = (0..=255).collect();
        for set in 0..5 {
            metered(|m| {
                let encoded = encode(&bytes, set, m).unwrap();
                let decoded = decode(&encoded, set == 4, m).unwrap().unwrap();
                assert_eq!(decoded, bytes);
            });
        }
        for (text, expected) in [
            ("%C3%zz", Issue::Utf8(0)),
            ("%41%zz", Issue::Escape(3)),
            ("é%C3%zz", Issue::Utf8(1)),
            ("%ED%A0%80", Issue::Utf8(0)),
            ("%F4%90%80%80", Issue::Utf8(0)),
            ("%e2%82", Issue::Utf8(0)),
        ] {
            assert_eq!(
                metered(|m| decode_text(text, false, m).unwrap()),
                Err(expected),
                "{text}"
            );
        }
    }
    #[test]
    fn protocol_url_round_trip_unicode16_and_strict_precedence() {
        for text in [
            "https://例え.jp/",
            "https://\u{1c89}.com/",
            "foo://Ex%41mple/",
            "foo:/.//host/path",
            "mailto:x",
            "https://[::ffff:1.2.3.4]/",
            "https://a/%c3%a9",
        ] {
            let url = metered(|m| parse(text, None, m).unwrap().unwrap());
            let again = metered(|m| parse(url.as_str(), None, m).unwrap().unwrap());
            assert_eq!(again, url);
        }
        for text in ["https://\u{323b0}.jp/", "https://xn--031o.jp/"] {
            assert_eq!(
                metered(|m| parse(text, None, m).unwrap()),
                Err(Issue::Url(5, None))
            );
        }
        for (text, issue) in [
            (format!("https://{}:99999/", "a".repeat(64)), 5),
            (format!("https://{}@x/", "a".repeat(1025)), 4),
            (format!("file://{}/", "a".repeat(1025)), 4),
            ("https:///x".into(), 2),
            ("https://user@bad^host:99999/".into(), 9),
        ] {
            assert_eq!(
                metered(|m| parse(&text, None, m).unwrap()),
                Err(Issue::Url(issue, None))
            );
        }
        let text = format!("foo://{}/", "é".repeat(170));
        let url = metered(|m| parse(&text, None, m).unwrap().unwrap());
        assert_eq!(
            metered(|m| parse(url.as_str(), None, m).unwrap().unwrap()),
            url
        );
        let text = format!("foo://{}/", "é".repeat(171));
        assert_eq!(
            metered(|m| parse(&text, None, m).unwrap()),
            Err(Issue::Url(4, None))
        );
        assert_eq!(
            metered(|m| parse("", Some("mailto:x#f"), m).unwrap()),
            Err(Issue::Opaque)
        );
        assert_eq!(
            metered(|m| parse("#g", Some("mailto:x#f"), m).unwrap().unwrap()).as_str(),
            "mailto:x#g"
        );
    }
    #[test]
    fn protocol_rfc3986_resolution_profile() {
        let base = "http://a/b/c/d;p?q";
        let rows = [
            ("g:h", "g:h"),
            ("g", "http://a/b/c/g"),
            ("./g", "http://a/b/c/g"),
            ("g/", "http://a/b/c/g/"),
            ("/g", "http://a/g"),
            ("//g", "http://g/"),
            ("?y", "http://a/b/c/d;p?y"),
            ("g?y", "http://a/b/c/g?y"),
            ("#s", "http://a/b/c/d;p?q#s"),
            ("g#s", "http://a/b/c/g#s"),
            ("g?y#s", "http://a/b/c/g?y#s"),
            (";x", "http://a/b/c/;x"),
            ("g;x", "http://a/b/c/g;x"),
            ("g;x?y#s", "http://a/b/c/g;x?y#s"),
            ("", "http://a/b/c/d;p?q"),
            (".", "http://a/b/c/"),
            ("./", "http://a/b/c/"),
            ("..", "http://a/b/"),
            ("../", "http://a/b/"),
            ("../g", "http://a/b/g"),
            ("../..", "http://a/"),
            ("../../", "http://a/"),
            ("../../g", "http://a/g"),
            ("../../../g", "http://a/g"),
            ("../../../../g", "http://a/g"),
            ("/./g", "http://a/g"),
            ("/../g", "http://a/g"),
            ("g.", "http://a/b/c/g."),
            (".g", "http://a/b/c/.g"),
            ("g..", "http://a/b/c/g.."),
            ("..g", "http://a/b/c/..g"),
            ("./../g", "http://a/b/g"),
            ("./g/.", "http://a/b/c/g/"),
            ("g/./h", "http://a/b/c/g/h"),
            ("g/../h", "http://a/b/c/h"),
            ("g;x=1/./y", "http://a/b/c/g;x=1/y"),
            ("g;x=1/../y", "http://a/b/c/y"),
            ("g?y/./x", "http://a/b/c/g?y/./x"),
            ("g?y/../x", "http://a/b/c/g?y/../x"),
            ("g#s/./x", "http://a/b/c/g#s/./x"),
            ("g#s/../x", "http://a/b/c/g#s/../x"),
        ];
        for (reference, expected) in rows {
            assert_eq!(
                metered(|m| parse(reference, Some(base), m).unwrap().unwrap()).as_str(),
                expected,
                "{reference}"
            );
        }
    }
    #[test]
    fn protocol_exact_scratch_string_and_work_admission() {
        metered(|m| {
            m.available = 5;
            assert!(matches!(encode(b"  ", 0, m), Err(RuntimeError::Limit(_))));
            assert_eq!(m.scratch, 0);
        });
        metered(|m| {
            m.available = 6;
            assert_eq!(encode(b"  ", 0, m).unwrap(), "%20%20");
            assert_eq!(m.scratch, 6);
        });
        metered(|m| {
            m.string_bytes = 5;
            assert!(matches!(encode(b"  ", 0, m), Err(RuntimeError::Limit(_))));
            assert_eq!(m.scratch, 0);
        });
        let needed = parser_admission(10, 1).unwrap();
        for available in [needed - 1, needed] {
            metered(|m| {
                m.available = available;
                let result = parse("https://a/", None, m);
                assert_eq!(result.is_ok(), available == needed);
            });
        }
        let cancellation = rava_host::transport::Cancellation::default();
        cancellation.cancel();
        let mut steps = 65535;
        let mut m = Meter {
            steps: &mut steps,
            maximum_steps: None,
            available: 1_000_000,
            scratch: 0,
            string_bytes: 1_000_000,
            cancellation: Some(&cancellation),
        };
        assert!(matches!(
            encode(b"abc", 0, &mut m),
            Err(RuntimeError::TaskCancelled)
        ));
    }
    #[test]
    fn protocol_http_syntax_covers_ascii_and_unicode() {
        for byte in 0u8..=127 {
            let text = format!("a{}z", byte as char);
            let valid = tchar(byte as char);
            assert_eq!(metered(|m| name_issue(&text, m).unwrap()).is_none(), valid);
            let valid = byte == 9 || (32..=126).contains(&byte);
            assert_eq!(
                metered(|m| header_issue(&text, m).unwrap()).is_none(),
                valid
            );
            let valid = matches!(byte,0x21|0x23..=0x2b|0x2d..=0x3a|0x3c..=0x5b|0x5d..=0x7e);
            assert_eq!(
                metered(|m| cookie_issue(&text, m).unwrap()).is_none(),
                valid
            );
        }
        for text in ["", "abc", "\"\"", "\"abc\"", "a=b"] {
            assert_eq!(metered(|m| cookie_issue(text, m).unwrap()), None);
        }
        for text in ["é", "a b", "a;b", "a,b", "\"a", "\"", "a\"", "\"a\"b"] {
            assert!(
                metered(|m| cookie_issue(text, m).unwrap()).is_some(),
                "{text}"
            );
        }
    }
    #[test]
    fn protocol_unicode16_idna_conformance_corpus() {
        use idna::uts46::{AsciiDenyList, DnsLength, Hyphens, Uts46};
        fn unescape(text: &str) -> Vec<u8> {
            if text == "\"\"" {
                return vec![];
            }
            let mut chars = text.chars();
            let mut output = Vec::new();
            while let Some(c) = chars.next() {
                let value = if c == '\\' {
                    match chars.next().unwrap() {
                        'u' => {
                            let mut n = 0;
                            for _ in 0..4 {
                                n = n * 16 + chars.next().unwrap().to_digit(16).unwrap();
                            }
                            n
                        }
                        'x' => {
                            assert_eq!(chars.next(), Some('{'));
                            let mut n = 0;
                            loop {
                                let c = chars.next().unwrap();
                                if c == '}' {
                                    break;
                                }
                                n = n * 16 + c.to_digit(16).unwrap();
                            }
                            n
                        }
                        '\\' => u32::from('\\'),
                        c => panic!("escape {c}"),
                    }
                } else {
                    u32::from(c)
                };
                if let Some(c) = char::from_u32(value) {
                    let mut bytes = [0; 4];
                    output.extend_from_slice(c.encode_utf8(&mut bytes).as_bytes());
                } else {
                    assert!((0xd800..=0xdfff).contains(&value));
                    output.extend_from_slice(&[
                        (0xe0 | (value >> 12)) as u8,
                        (0x80 | ((value >> 6) & 63)) as u8,
                        (0x80 | (value & 63)) as u8,
                    ]);
                }
            }
            output
        }
        let corpus = include_str!("../../../stdlib/unicode/16.0.0/idna/IdnaTestV2.txt");
        let mut count = 0;
        let mut failures = Vec::new();
        let mut positive = 0;
        for (index, line) in corpus.lines().enumerate() {
            let text = line.split('#').next().unwrap().trim();
            if text.is_empty() {
                continue;
            }
            let fields: Vec<_> = text.split(';').map(str::trim).collect();
            assert!(fields.len() >= 7);
            let input = unescape(fields[0]);
            let unicode = if fields[1].is_empty() {
                input.clone()
            } else {
                unescape(fields[1])
            };
            let expected = if fields[3].is_empty() {
                unicode
            } else {
                unescape(fields[3])
            };
            let status = if fields[4].is_empty() {
                fields[2]
            } else {
                fields[4]
            };
            let success = status.is_empty() || status == "[]";
            let actual = Uts46::new().to_ascii(
                &input,
                AsciiDenyList::STD3,
                Hyphens::Check,
                DnsLength::Verify,
            );
            let matches = match actual {
                Ok(value) => success && value.as_bytes() == expected,
                Err(_) => !success,
            };
            count += 1;
            positive += usize::from(success);
            if !matches {
                failures.push(index + 1)
            }
        }
        eprintln!(
            "IDNA Unicode16 rows={count} successful={positive} mismatched_lines={failures:?}"
        );
        assert_eq!(count, 6389);
        assert!(failures.is_empty());
    }

    #[test]
    fn protocol_pinned_whatwg_corpus_successes_are_canonical() {
        let rows: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tools/verification/fixtures/url-whatwg-2.5.8.json"
        ))
        .unwrap();
        let mut accepted = 0;
        let mut refused = 0;
        let mut invalid_bases = 0;
        let mut failures = Vec::new();
        for (i, row) in rows.as_array().unwrap().iter().enumerate() {
            let Some(input) = row["input"].as_str() else {
                continue;
            };
            let base = row["base"].as_str();
            if let Some(base) = base
                && metered(|m| parse(base, None, m).unwrap()).is_err()
            {
                invalid_bases += 1;
                continue;
            }
            match metered(|m| parse(input, base, m).unwrap()) {
                Ok(value) => {
                    accepted += 1;
                    if row["failure"] == true || row["href"].as_str() != Some(value.as_str()) {
                        failures.push((
                            i,
                            input.to_string(),
                            value.to_string(),
                            row["href"].clone(),
                        ));
                    }
                    assert_eq!(
                        metered(|m| parse(value.as_str(), None, m).unwrap().unwrap()),
                        value,
                        "row {i}"
                    );
                }
                Err(_) => refused += 1,
            }
        }
        eprintln!(
            "WHATWG rows accepted={accepted} strict_refusals={refused} inadmissible_bases={invalid_bases} mismatches={failures:?}"
        );
        assert_eq!((accepted, refused, invalid_bases), (299, 445, 75));
        assert!(failures.is_empty());
    }
    #[test]
    fn protocol_unicode_pin_reaches_existing_url_consumers() {
        for host in ["\u{323b0}.jp", "xn--031o.jp"] {
            assert!(rava_format::markup::url(&format!("https://{host}/"), None, 4096).is_err());
            assert!(rava_services::provider::origin(&format!("https://{host}")).is_err());
            assert!(rava_services::mail::recipient(&format!("a@{host}")).is_err());
        }
        let host = format!("{}.com", "a".repeat(64));
        assert!(rava_format::markup::url(&format!("https://{host}/"), None, 4096).is_ok());
        assert_eq!(
            metered(|m| parse(&format!("https://{host}/"), None, m).unwrap()),
            Err(Issue::Url(5, None))
        );
    }
}
