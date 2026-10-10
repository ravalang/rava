//! Iterative catalog pattern validation and borrowed child slices.
use super::*;

pub(super) struct Parsed<'a> {
    pub(super) name: &'a str,
    pub(super) body: Option<&'a str>,
}
pub(super) fn parse<'a>(
    text: &'a str,
    initial_depth: usize,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Parsed<'a>, Diagnostic> {
    charge(4)?;
    if text.is_empty() || text.len() > 16_384 || initial_depth >= MAX_TYPE_DEPTH {
        return Err(invalid(
            at,
            "A borrowed resource pattern must fit the checked byte and depth limits.",
        ));
    }
    let mut depth = 0usize;
    let mut state = 0u8; // name required, name in progress, or completed child list.
    let mut segment = false;
    let mut first_open = None;
    for index in 0..text.len() {
        charge(5)?;
        let byte = text.as_bytes()[index];
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' => {
                if state == 2 {
                    return Err(invalid(
                        at,
                        "A resource pattern requires a delimiter after its arguments.",
                    ));
                }
                state = 1;
                segment = true;
            }
            b'.' if state == 1 && segment => segment = false,
            b'<' if state == 1 && segment => {
                if depth == 0 {
                    if first_open.is_some() {
                        return Err(invalid(at, "A resource pattern has one complete root."));
                    }
                    first_open = Some(index);
                }
                depth += 1;
                if initial_depth.saturating_add(depth) >= MAX_TYPE_DEPTH {
                    return Err(invalid(
                        at,
                        "A borrowed resource pattern exceeds the checked type depth.",
                    ));
                }
                state = 0;
                segment = false;
            }
            b',' if depth > 0 && (state == 2 || state == 1 && segment) => {
                state = 0;
                segment = false;
            }
            b'>' if depth > 0 && (state == 2 || state == 1 && segment) => {
                depth -= 1;
                state = 2;
                if depth == 0 && index + 1 != text.len() {
                    return Err(invalid(
                        at,
                        "A resource pattern retains its complete closing delimiter.",
                    ));
                }
            }
            _ => {
                return Err(invalid(
                    at,
                    "A resource pattern needs dotted ASCII names and balanced nonempty arguments.",
                ));
            }
        }
    }
    charge(4)?;
    if depth != 0 || !(state == 2 || state == 1 && segment) {
        return Err(invalid(
            at,
            "A resource pattern needs a complete name and balanced arguments.",
        ));
    }
    Ok(match first_open {
        Some(index) => Parsed {
            name: &text[..index],
            body: Some(&text[index + 1..text.len() - 1]),
        },
        None => Parsed {
            name: text,
            body: None,
        },
    })
}

#[derive(Clone, Copy)]
pub(super) struct Children<'a> {
    body: &'a str,
    parameters: &'static [&'static str],
    arguments: &'a [Ty],
    depth: usize,
    offset: usize,
}
impl<'a> Children<'a> {
    pub(super) fn is_empty_with_work(
        &self,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<bool, Diagnostic> {
        charge(4)?;
        Ok(self.offset == self.body.len())
    }

    pub(super) fn new(
        body: &'a str,
        parameters: &'static [&'static str],
        arguments: &'a [Ty],
        depth: usize,
    ) -> Self {
        Self {
            body,
            parameters,
            arguments,
            depth,
            offset: 0,
        }
    }
    pub(super) fn next(
        &mut self,
        at: Span,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<TypeRecipe<'a>>, Diagnostic> {
        charge(4)?;
        if self.offset == self.body.len() {
            return Ok(None);
        }
        let start = self.offset;
        let mut index = start;
        let mut nesting = 0usize;
        while index < self.body.len() {
            charge(4)?;
            match self.body.as_bytes()[index] {
                b'<' => nesting += 1,
                b'>' => {
                    nesting = nesting.checked_sub(1).ok_or_else(|| {
                        invalid(at, "A resource child needs its complete balanced pattern.")
                    })?
                }
                b',' if nesting == 0 => break,
                _ => {}
            }
            index += 1;
        }
        charge(4)?;
        if index == start || nesting != 0 {
            return Err(invalid(
                at,
                "A resource child needs a complete nonempty pattern.",
            ));
        }
        let text = &self.body[start..index];
        let next = if index == self.body.len() {
            index
        } else {
            index + 1
        };
        // The parent parser validated the full body before this cursor existed.
        self.offset = next;
        Ok(Some(TypeRecipe::nested_pattern(
            text,
            self.parameters,
            self.arguments,
            self.depth,
            at,
        )))
    }
}
type PatternWorkspace<'a> = (
    &'a Children<'a>,
    Result<bool, Diagnostic>,
    bool,
    [&'a str; 3],
    &'a [Ty],
    &'static [&'static str],
    [usize; 8],
    [u8; 2],
    bool,
    Option<usize>,
    Parsed<'a>,
    Children<'a>,
    Span,
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Result<Parsed<'a>, Diagnostic>,
    Result<Option<TypeRecipe<'a>>, Diagnostic>,
);
pub(super) fn workspace_bytes() -> usize {
    size_of::<PatternWorkspace<'_>>()
}
