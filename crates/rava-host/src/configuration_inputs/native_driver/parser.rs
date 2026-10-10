use super::{LoadError, check_limit};

#[cfg(test)]
mod tests;

const HEADERS: [&str; 6] = [
    "Apple clang version ",
    "Debian clang version ",
    "clang version ",
    "Target: ",
    "Thread model: ",
    "InstalledDir: ",
];
pub(super) struct Token<'a>(&'a [u8]);
impl Token<'_> {
    pub(super) fn equals(&self, expected: &[u8]) -> bool {
        let mut bytes = self.0.iter().copied();
        std::iter::from_fn(|| {
            let next = bytes.next()?;
            Some(if next == b'\\' {
                bytes.next().expect("checked escape")
            } else {
                next
            })
        })
        .eq(expected.iter().copied())
    }
}
pub(super) trait Visitor {
    fn token(&mut self, command: usize, index: usize, token: Token<'_>);
    fn end_command(&mut self, command: usize, tokens: usize);
}
pub(super) struct Scanner<'a> {
    text: &'a str,
    at: usize,
    commands: usize,
    tokens: usize,
}
fn whitespace(value: char) -> bool {
    matches!(value, '\u{9}'..='\u{d}' | '\u{1c}'..='\u{20}' | '\u{85}' | '\u{a0}'
        | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}'
        | '\u{202f}' | '\u{205f}' | '\u{3000}')
}
fn separator(value: char) -> bool {
    matches!(value, '\u{a}'..='\u{d}' | '\u{1c}'..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}
fn skip_space(text: &str, at: &mut usize) {
    while let Some(value) = text[*at..].chars().next() {
        if !whitespace(value) {
            break;
        }
        *at += value.len_utf8();
    }
}
impl<'a> Scanner<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        Self {
            text,
            at: 0,
            commands: 0,
            tokens: 0,
        }
    }
    fn line(&mut self) -> Option<&'a str> {
        if self.at == self.text.len() {
            return None;
        }
        let rest = &self.text[self.at..];
        if let Some((at, value)) = rest.char_indices().find(|(_, value)| separator(*value)) {
            let mut end = at + value.len_utf8();
            if value == '\r' && rest.as_bytes().get(end) == Some(&b'\n') {
                end += 1;
            }
            self.at += end;
            Some(&rest[..at])
        } else {
            self.at = self.text.len();
            Some(rest)
        }
    }
    pub(super) fn scan(mut self, visitor: &mut impl Visitor) -> Result<usize, LoadError> {
        while let Some(line) = self.line() {
            let text = line.trim_matches(whitespace);
            if text.is_empty()
                || text == "(in-process)"
                || HEADERS.iter().any(|header| text.starts_with(header))
            {
                continue;
            }
            if !line.chars().next().is_some_and(whitespace) || !text.starts_with('"') {
                return Err(LoadError::Invalid("unsupported native driver trace record"));
            }
            check_limit("native driver trace commands", 16, self.commands + 1)?;
            let mut at = 0;
            let mut count = 0;
            while at < text.len() {
                skip_space(text, &mut at);
                if at == text.len() {
                    break;
                }
                if text.as_bytes()[at] != b'"' {
                    return Err(LoadError::Invalid("native driver arguments require quotes"));
                }
                at += 1;
                let start = at;
                let mut length = 0;
                while let Some(&value) = text.as_bytes().get(at) {
                    if value == b'"' {
                        break;
                    }
                    if value == 0 {
                        return Err(LoadError::Invalid("native driver argument contains NUL"));
                    }
                    if value == b'\\' {
                        at += 1;
                        if !matches!(text.as_bytes().get(at), Some(b'"' | b'\\')) {
                            return Err(LoadError::Invalid(
                                "unsupported native driver argument escape",
                            ));
                        }
                    }
                    at += 1;
                    length += 1;
                    check_limit("native driver argument bytes", 4096, length)?;
                }
                if at == text.len() {
                    return Err(LoadError::Invalid("unterminated native driver argument"));
                }
                let token = Token(&text.as_bytes()[start..at]);
                if count == 0 && token.0.first() != Some(&b'/') {
                    return Err(LoadError::Invalid(
                        "native driver executable requires an absolute path",
                    ));
                }
                at += 1;
                if text[at..]
                    .chars()
                    .next()
                    .is_some_and(|value| !whitespace(value))
                {
                    return Err(LoadError::Invalid(
                        "native driver arguments require separators",
                    ));
                }
                check_limit("native driver trace tokens", 4096, self.tokens + 1)?;
                self.tokens += 1;
                visitor.token(self.commands, count, token);
                count += 1;
            }
            visitor.end_command(self.commands, count);
            self.commands += 1;
        }
        if self.commands == 0 {
            return Err(LoadError::Invalid(
                "native driver trace contains no command",
            ));
        }
        Ok(self.commands)
    }
}
