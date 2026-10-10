//! Bounded spelling assistance admits decoding and each reached matrix cell.
use super::*;
use std::mem::size_of;

const SCALARS: usize = 129;
type Workspace<'a> = (
    [Vec<char>; 3],
    [Vec<usize>; 3],
    std::str::Chars<'a>,
    [std::ops::Range<usize>; 3],
    [&'a str; 5],
    [&'a [char]; 2],
    [&'a [usize]; 3],
    Option<u8>,
    Option<char>,
    [usize; 12],
    [char; 2],
    [&'a mut dyn FnMut(usize) -> Result<(), Diagnostic>; 4],
    Result<Vec<char>, Diagnostic>,
    [Result<Option<usize>, Diagnostic>; 2],
);

pub(super) const fn metadata_bytes() -> usize {
    // Each reserved character buffer holds at most 129 scalars. Three exact
    // row buffers coexist through the two header swaps after every row.
    size_of::<Workspace<'static>>()
        + 2 * SCALARS * size_of::<char>()
        + 3 * SCALARS * size_of::<usize>()
}

fn decode(
    text: &str,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Vec<char>, Diagnostic> {
    charge(2)?;
    let mut values = Vec::with_capacity(SCALARS);
    let mut chars = text.chars();
    for _ in 0..SCALARS {
        // Inspect only the leading byte, then admit the complete valid UTF-8
        // scalar before Chars decodes it. The unread tail stays untouched.
        charge(2)?;
        let Some(&first) = chars.as_str().as_bytes().first() else {
            break;
        };
        charge(3)?;
        let bytes = if first < 0x80 {
            1
        } else if first < 0xe0 {
            2
        } else if first < 0xf0 {
            3
        } else {
            4
        };
        charge(bytes + 2)?;
        let value = chars.next().expect("a complete borrowed UTF-8 scalar");
        values.push(value);
    }
    Ok(values)
}

pub(super) fn distance(
    left: &str,
    right: &str,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<usize>, Diagnostic> {
    charge(2)?;
    let a = decode(left, charge)?;
    let b = decode(right, charge)?;
    charge(5)?;
    if a.len() > 128 || b.len() > 128 {
        return Ok(None);
    }
    let limit = if a.len() <= 3 { 1 } else { 2 };
    if a.len().abs_diff(b.len()) > limit {
        return Ok(None);
    }
    // The first two rows reproduce the ordinary initial state. A third buffer
    // is reused after each row; its old values are replaced before any read.
    let length = b.len() + 1;
    charge(2 * length + 4)?;
    let mut previous: Vec<usize> = (0..length).collect();
    let mut before = previous.clone();
    let mut row = Vec::with_capacity(length);
    for i in 0..a.len() {
        charge(length + 3)?;
        let ac = a[i];
        row.clear();
        row.resize(length, i + 1);
        for j in 0..b.len() {
            charge(13)?;
            let bc = b[j];
            row[j + 1] = (row[j] + 1)
                .min(previous[j + 1] + 1)
                .min(previous[j] + usize::from(ac != bc));
            charge(2)?;
            if i > 0 && j > 0 {
                charge(4)?;
                if ac == b[j - 1] && a[i - 1] == bc {
                    charge(4)?;
                    row[j + 1] = row[j + 1].min(before[j - 1] + 1);
                }
            }
        }
        charge(20)?;
        std::mem::swap(&mut before, &mut previous);
        std::mem::swap(&mut previous, &mut row);
    }
    charge(3)?;
    Ok((previous[b.len()] <= limit).then_some(previous[b.len()]))
}

#[cfg(test)]
mod tests;
