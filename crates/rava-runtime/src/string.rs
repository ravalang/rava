//! String kernels shared by reference and native execution, behind bundled bindings.
use super::string_unicode::{self as unicode, Meter, Unit};
use super::*;
use num_traits::ToPrimitive;
use std::ops::Range;

const _: () = {
    const fn unicode_16(version: (u64, u64, u64)) -> bool {
        version.0 == 16 && version.1 == 0 && version.2 == 0
    }
    assert!(unicode_16(unicode_segmentation::UNICODE_VERSION));
    let normalization = unicode_normalization::UNICODE_VERSION;
    assert!(normalization.0 == 16 && normalization.1 == 0 && normalization.2 == 0);
    assert!(unicode_16(unicode_case_mapping::UNICODE_VERSION));
    assert!(unicode_16(caseless::UNICODE_VERSION));
    assert!(unicode_16(super::string_data::VERSION));
};
impl Runtime {
    pub(super) fn string_read<T>(
        &mut self,
        a: u64,
        b: Option<u64>,
        operation: impl FnOnce(&str, Option<&str>, &mut Meter<'_>) -> Result<T, RuntimeError>,
    ) -> Result<T, RuntimeError> {
        self.get_string(a)?;
        if let Some(b) = b {
            self.get_string(b)?;
        }
        let ai = self.index(a)?;
        let bi = b.map(|b| self.index(b)).transpose()?;
        let available = self
            .heap_budget
            .saturating_sub(self.charged_bytes)
            .saturating_sub(self.collection_temporary);
        let string_bytes = self.budgets.string_bytes;
        let cancellation = self.task_cancellation();
        let Self {
            slots,
            steps,
            limits,
            ..
        } = self;
        let Some(ManagedValue::String(input)) = slots[ai].value.as_ref() else {
            return Err(RuntimeError::InvalidKind);
        };
        let second = bi.and_then(|i| match slots[i].value.as_ref() {
            Some(ManagedValue::String(s)) => Some(s.as_str()),
            _ => None,
        });
        operation(
            input,
            second,
            &mut Meter {
                steps,
                maximum_steps: limits.steps,
                available,
                scratch: 0,
                string_bytes,
                cancellation: Some(&cancellation),
            },
        )
    }
    pub(super) fn string_index(&self, value: u64, kind: u32) -> Result<&BigInt, RuntimeError> {
        let nat = self.rf(value, kind, 0)?;
        let nat_kind = self.field_kind(kind, 0)?;
        self.get(self.rf(nat, nat_kind, 0)?)
    }
    pub(super) fn string_new_index(
        &mut self,
        kind: u32,
        value: usize,
    ) -> Result<u64, RuntimeError> {
        let nat = self.natural(self.field_kind(kind, 0)?, value)?;
        self.build_record(kind, &[nat])
    }
    pub(super) fn string_copy(
        &mut self,
        input: u64,
        range: Range<usize>,
    ) -> Result<u64, RuntimeError> {
        let source = self
            .get_string(input)?
            .get(range)
            .ok_or(RuntimeError::InvalidKind)?;
        self.revised_charge(0, 128 + source.len() * 2)?;
        let mut output = String::new();
        output
            .try_reserve_exact(source.len())
            .map_err(|_| RuntimeError::allocation("String bytes", Some(source.len() as u64)))?;
        output.push_str(source);
        self.allocate_string(output)
    }
    pub(super) fn string_range_issue(
        &mut self,
        out: u32,
        case: usize,
        start: u64,
        until: u64,
        length: usize,
    ) -> Result<u64, RuntimeError> {
        let issue = self.payload_kind(out, 1)?;
        let payload = self.payload_kind(issue, case)?;
        let value = if case == 0 {
            self.build_record(payload, &[start, until])?
        } else {
            let count = self.natural(self.field_kind(payload, 2)?, length)?;
            self.build_record(payload, &[start, until, count])?
        };
        let reason = self.tagged(issue, case, value)?;
        self.tagged(out, 1, reason)
    }
    pub(super) fn string_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::strings::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let a = args[0].0;
        match code {
            117 => self.natural(out, self.get_string(a)?.len()),
            118 | 119 => {
                let unit = if code == 118 {
                    Unit::Scalar
                } else {
                    Unit::Grapheme
                };
                let n = self.string_read(a, None, |s, _, m| unicode::count(s, unit, m))?;
                self.natural(out, n)
            }
            120 | 121 => {
                let index = self.string_index(args[1].0, args[1].1)?;
                let Some(start) = index
                    .to_usize()
                    .filter(|n| *n < self.get_string(a).map_or(0, str::len))
                else {
                    return self.tagged(out, 1, 0);
                };
                let unit = if code == 120 {
                    Unit::Scalar
                } else {
                    Unit::Grapheme
                };
                let (_, range) = self.string_read(a, None, |s, _, m| {
                    unicode::coordinates(s, unit, start, start + 1, m)
                })?;
                if let Some(range) = range {
                    let value = self.string_copy(a, range)?;
                    self.tagged(out, 0, value)
                } else {
                    self.tagged(out, 1, 0)
                }
            }
            122 | 123 => {
                let (range, kind) = args[1];
                let start = self.rf(range, kind, 0)?;
                let until = self.rf(range, kind, 1)?;
                let first = self.string_index(start, self.field_kind(kind, 0)?)?;
                let last = self.string_index(until, self.field_kind(kind, 1)?)?;
                if first > last {
                    return self.string_range_issue(out, 0, start, until, 0);
                }
                let first = first.to_usize().unwrap_or(usize::MAX);
                let last = last.to_usize().unwrap_or(usize::MAX);
                let unit = if code == 122 {
                    Unit::Scalar
                } else {
                    Unit::Grapheme
                };
                let (n, range) = self.string_read(a, None, |s, _, m| {
                    unicode::coordinates(s, unit, first, last, m)
                })?;
                if let Some(range) = range {
                    let value = self.string_copy(a, range)?;
                    self.tagged(out, 0, value)
                } else {
                    self.string_range_issue(out, 1, start, until, n)
                }
            }
            124..=127 => {
                let unit = match code {
                    124 => Unit::Scalar,
                    125 => Unit::Grapheme,
                    _ => Unit::Word,
                };
                let ranges = self.string_read(a, None, |s, _, m| {
                    unicode::segments(s, unit, code == 127, m)
                })?;
                self.temporary(ranges.capacity(), std::mem::size_of::<Range<usize>>())?;
                let mut values = self.vector(ranges.len())?;
                for range in ranges {
                    values.push(self.string_copy(a, range)?);
                }
                self.build_list(out, &values)
            }
            128 => {
                let start = self.string_index(args[2].0, args[2].1)?.to_usize();
                let length =
                    self.string_read(a, None, |s, _, m| unicode::count(s, Unit::Scalar, m))?;
                let Some(start) = start.filter(|s| *s <= length) else {
                    let issue = self.payload_kind(out, 1)?;
                    let payload = self.payload_kind(issue, 0)?;
                    let length = self.natural(self.field_kind(payload, 1)?, length)?;
                    let payload = self.build_record(payload, &[args[2].0, length])?;
                    let issue = self.tagged(issue, 0, payload)?;
                    return self.tagged(out, 1, issue);
                };
                let found = self.string_read(a, Some(args[1].0), |s, p, m| {
                    unicode::find(s, p.ok_or(RuntimeError::InvalidKind)?, start, m)
                })?;
                let option = self.payload_kind(out, 0)?;
                let value = if let Some(range) = found {
                    let range_kind = self.payload_kind(option, 0)?;
                    let first =
                        self.string_new_index(self.field_kind(range_kind, 0)?, range.start)?;
                    let last = self.string_new_index(self.field_kind(range_kind, 1)?, range.end)?;
                    let range = self.build_record(range_kind, &[first, last])?;
                    self.tagged(option, 0, range)?
                } else {
                    self.tagged(option, 1, 0)?
                };
                self.tagged(out, 0, value)
            }
            129 => {
                let form = self.variant(args[1].0, args[1].1)?.case;
                let output = self.string_read(a, None, |s, _, m| unicode::normalize(s, form, m))?;
                self.allocate_string(output)
            }
            130..=132 => {
                let output = self.string_read(a, None, |s, _, m| unicode::casing(s, code, m))?;
                self.allocate_string(output)
            }
            200..=218 | 399 => self.string_text_operation(code, args, out),
            219..=225 => self.string_number_operation(code, args, out),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}
