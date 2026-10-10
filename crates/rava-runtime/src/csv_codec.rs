//! The fixed UTF-8 CSV profile; no host I/O or implicit header conversion.
use super::RuntimeError;
use super::string_unicode::Meter;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Location {
    pub at: usize,
    pub row: usize,
    pub column: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Issue {
    Unexpected(Location),
    UnclosedQuote(Location),
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Field {
    pub start: usize,
    pub end: usize,
    pub bytes: usize,
    pub quoted: bool,
}
pub(super) struct Parsed {
    pub fields: Vec<Field>,
    pub rows: Vec<Range<usize>>,
}
impl Parsed {
    pub fn storage(&self) -> usize {
        self.fields.capacity() * std::mem::size_of::<Field>()
            + self.rows.capacity() * std::mem::size_of::<Range<usize>>()
    }
}
enum Event {
    Field(Field),
    Row,
}
fn limit(n: usize, maximum: usize) -> Result<(), RuntimeError> {
    if n > maximum {
        Err(RuntimeError::budget(
            "collection entries",
            maximum as u64,
            Some(n as u64),
        ))
    } else {
        Ok(())
    }
}
fn scan(
    input: &str,
    maximum: usize,
    m: &mut Meter<'_>,
    mut emit: impl FnMut(Event, &mut Meter<'_>) -> Result<(), RuntimeError>,
) -> Result<Result<(usize, usize), Issue>, RuntimeError> {
    if input.is_empty() {
        return Ok(Ok((0, 0)));
    }
    let (mut byte, mut at, mut row, mut column, mut fields) = (0, 0, 0, 0, 0);
    loop {
        m.tick()?;
        limit(row + 1, maximum)?;
        limit(column + 1, maximum)?;
        let quoted = input.as_bytes().get(byte) == Some(&b'"');
        if quoted {
            m.tick()?;
            byte += 1;
            at += 1;
        }
        let start = byte;
        let mut bytes = 0;
        let end = loop {
            if byte == input.len() {
                if quoted {
                    return Ok(Err(Issue::UnclosedQuote(Location { at, row, column })));
                }
                break byte;
            }
            let c = input[byte..].chars().next().unwrap();
            m.ticks(c.len_utf8())?;
            if quoted && c == '"' {
                if input.as_bytes().get(byte + 1) == Some(&b'"') {
                    m.tick()?;
                    byte += 2;
                    at += 2;
                    bytes += 1;
                    continue;
                }
                let end = byte;
                byte += 1;
                at += 1;
                break end;
            }
            if !quoted {
                if c == '"' {
                    return Ok(Err(Issue::Unexpected(Location { at, row, column })));
                }
                if matches!(c, ',' | '\r' | '\n') {
                    break byte;
                }
            }
            byte += c.len_utf8();
            at += 1;
            bytes += c.len_utf8();
        };
        super::protocol_codec::size(bytes, m)?;
        emit(
            Event::Field(Field {
                start,
                end,
                bytes,
                quoted,
            }),
            m,
        )?;
        fields += 1;
        if byte == input.len() {
            emit(Event::Row, m)?;
            return Ok(Ok((row + 1, fields)));
        }
        m.tick()?;
        match input.as_bytes()[byte] {
            b',' => {
                byte += 1;
                at += 1;
                column += 1;
                continue;
            }
            b'\n' => {
                byte += 1;
                at += 1;
            }
            b'\r' if input.as_bytes().get(byte + 1) == Some(&b'\n') => {
                m.tick()?;
                byte += 2;
                at += 2;
            }
            _ => return Ok(Err(Issue::Unexpected(Location { at, row, column }))),
        }
        emit(Event::Row, m)?;
        row += 1;
        column = 0;
        if byte == input.len() {
            return Ok(Ok((row, fields)));
        }
    }
}
pub(super) fn parse(
    input: &str,
    maximum: usize,
    m: &mut Meter<'_>,
) -> Result<Result<Parsed, Issue>, RuntimeError> {
    let (row_count, field_count) = match scan(input, maximum, m, |_, _| Ok(()))? {
        Ok(n) => n,
        Err(e) => return Ok(Err(e)),
    };
    let mut fields = m.vector(field_count)?;
    let mut rows = m.vector(row_count)?;
    let mut start = 0;
    scan(input, maximum, m, |event, m| {
        m.tick()?;
        match event {
            Event::Field(f) => fields.push(f),
            Event::Row => {
                rows.push(start..fields.len());
                start = fields.len();
            }
        }
        Ok(())
    })?
    .map_err(|_| RuntimeError::InvalidKind)?;
    Ok(Ok(Parsed { fields, rows }))
}
pub(super) fn field(input: &str, f: Field, m: &mut Meter<'_>) -> Result<String, RuntimeError> {
    let mut out = super::protocol_codec::buffer(f.bytes, m)?;
    let text = &input[f.start..f.end];
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        m.ticks(c.len_utf8())?;
        if f.quoted && c == '"' {
            m.tick()?;
            if chars.next() != Some('"') {
                return Err(RuntimeError::InvalidKind);
            }
        }
        m.ticks(c.len_utf8())?;
        out.push(c);
    }
    Ok(out)
}
pub(super) fn quoted(input: &str, m: &mut Meter<'_>) -> Result<bool, RuntimeError> {
    let mut result = input.is_empty();
    for &b in input.as_bytes() {
        m.tick()?;
        result |= matches!(b, b',' | b'"' | b'\r' | b'\n');
    }
    Ok(result)
}
pub(super) fn rendered_length(
    input: &str,
    quoted: bool,
    mut total: usize,
    m: &mut Meter<'_>,
) -> Result<usize, RuntimeError> {
    total = total
        .checked_add(input.len())
        .and_then(|n| n.checked_add(2 * usize::from(quoted)))
        .ok_or(RuntimeError::budget(
            "String bytes",
            m.string_bytes as u64,
            None,
        ))?;
    super::protocol_codec::size(total, m)?;
    for &b in input.as_bytes() {
        m.tick()?;
        if b == b'"' {
            total = total.checked_add(1).ok_or(RuntimeError::budget(
                "String bytes",
                m.string_bytes as u64,
                None,
            ))?;
            super::protocol_codec::size(total, m)?;
        }
    }
    Ok(total)
}
pub(super) fn render_field(
    input: &str,
    quoted: bool,
    out: &mut String,
    m: &mut Meter<'_>,
) -> Result<(), RuntimeError> {
    if quoted {
        m.tick()?;
        out.push('"');
    }
    for c in input.chars() {
        m.ticks(c.len_utf8())?;
        if c == '"' {
            m.tick()?;
            out.push('"');
        }
        m.ticks(c.len_utf8())?;
        out.push(c);
    }
    if quoted {
        m.tick()?;
        out.push('"');
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ResourceLimit;
    fn meter(steps: &mut u64) -> Meter<'_> {
        Meter {
            steps,
            maximum_steps: None,
            available: usize::MAX,
            scratch: 0,
            string_bytes: usize::MAX,
            cancellation: None,
        }
    }
    #[test]
    fn csv_independent_values_and_exact_profile_positions() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../rava-compiler/tests/fixtures/standard-csv.json"
        ))
        .unwrap();
        for row in fixture["cases"].as_array().unwrap() {
            let mut steps = 0;
            let mut m = meter(&mut steps);
            let input = row["wire"].as_str().unwrap();
            let parsed = parse(input, 1000, &mut m).unwrap().unwrap();
            let rows: Vec<Vec<String>> = parsed
                .rows
                .iter()
                .map(|r| {
                    parsed.fields[r.clone()]
                        .iter()
                        .map(|&f| field(input, f, &mut m).unwrap())
                        .collect()
                })
                .collect();
            assert_eq!(serde_json::json!(rows), row["rows"], "{input:?}");
        }
        for row in fixture["errors"].as_array().unwrap() {
            let mut steps = 0;
            let mut m = meter(&mut steps);
            let issue = parse(row["wire"].as_str().unwrap(), 1000, &mut m)
                .unwrap()
                .err()
                .unwrap();
            let l = Location {
                at: row["at"].as_u64().unwrap() as usize,
                row: row["row"].as_u64().unwrap() as usize,
                column: row["column"].as_u64().unwrap() as usize,
            };
            assert_eq!(
                issue,
                if row["issue"] == "Unexpected" {
                    Issue::Unexpected(l)
                } else {
                    Issue::UnclosedQuote(l)
                }
            );
        }
    }
    #[test]
    fn csv_exact_descriptor_memory_and_per_list_limits() {
        let bytes = 4 * std::mem::size_of::<Field>() + 2 * std::mem::size_of::<Range<usize>>();
        for available in [bytes - 1, bytes] {
            let mut steps = 0;
            let mut m = meter(&mut steps);
            m.available = available;
            let result = parse(",\n,", 2, &mut m);
            if available == bytes {
                assert_eq!(result.unwrap().unwrap().storage(), bytes);
            } else {
                assert!(matches!(result, Err(RuntimeError::Limit(_))));
            }
        }
        let mut steps = 0;
        let mut m = meter(&mut steps);
        assert!(matches!(
            parse("a,b\"", 1, &mut m),
            Err(RuntimeError::Limit(_))
        ));
        let mut m = meter(&mut steps);
        assert_eq!(
            parse("a,b\"", 2, &mut m).unwrap().err(),
            Some(Issue::Unexpected(Location {
                at: 3,
                row: 0,
                column: 1
            }))
        );
    }
    #[test]
    fn csv_empty_fields_are_metered_and_cancellable() {
        let cancellation = rava_host::transport::Cancellation::default();
        cancellation.cancel();
        let mut steps = 0;
        let mut m = meter(&mut steps);
        m.cancellation = Some(&cancellation);
        assert!(matches!(
            parse(&",".repeat(65536), usize::MAX, &mut m),
            Err(RuntimeError::TaskCancelled)
        ));
        assert!(steps > 0);
        let mut m = meter(&mut steps);
        m.string_bytes = usize::MAX;
        assert!(matches!(
            rendered_length("\"", true, usize::MAX - 3, &mut m),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "String bytes",
                observed: None,
                ..
            }))
        ));
        let mut m = meter(&mut steps);
        m.string_bytes = usize::MAX;
        assert!(matches!(
            rendered_length("a", false, usize::MAX, &mut m),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "String bytes",
                ..
            }))
        ));
    }
}
