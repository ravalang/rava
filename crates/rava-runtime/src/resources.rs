//! Checked runtime primitives for explicit resources and exact temporal values.
use super::*;
use num_traits::{Signed, ToPrimitive, Zero};
use rava_core::resources::{self as contract, Schema};
impl Schema for Runtime {
    fn rule_public(&self, kind: u32) -> Option<bool> {
        self.metadata.get(&kind).and_then(|m| m.rule_public)
    }
    fn nominal_ref(&self, kind: u32) -> Option<&rava_core::NominalIdentity> {
        self.metadata.get(&kind).and_then(|m| m.nominal.as_ref())
    }
    fn type_form(&self, kind: u32) -> Option<&rava_source::identity::InlineType> {
        self.checked_type_form(kind)
    }
    fn form_kind(&self, form: &rava_source::identity::InlineType) -> Option<u32> {
        self.metadata
            .iter()
            .find(|(_, m)| m.form.as_ref() == Some(form))
            .map(|(kind, _)| *kind)
    }
    fn nominal(&self, kind: u32) -> Option<rava_core::NominalIdentity> {
        self.metadata.get(&kind).and_then(|m| m.nominal.clone())
    }
    fn name(&self, k: u32) -> String {
        match k {
            0 => "Int".into(),
            1 => "Bool".into(),
            2 => "Unit".into(),
            3 => "Number".into(),
            4 => "String".into(),
            _ => self.display_type(k, "unknown").into(),
        }
    }
    fn role(&self, k: u32) -> u8 {
        self.role(k)
    }
    fn fields(&self, k: u32) -> Option<Vec<(String, u32)>> {
        self.schema_index(k)
            .ok()
            .map(|i| &self.schemas[i])
            .map(|s| {
                s.fields
                    .iter()
                    .map(|f| (f.name.clone(), f.kind.unwrap_or(NO_PAYLOAD)))
                    .collect()
            })
    }
    fn cases(&self, k: u32) -> Option<Vec<(String, Option<u32>)>> {
        self.variant_schema_index(k)
            .ok()
            .map(|i| &self.variant_schemas[i])
            .map(|s| {
                s.cases
                    .iter()
                    .map(|c| (c.name.clone(), c.payload_kind.filter(|k| *k != NO_PAYLOAD)))
                    .collect()
            })
    }
}
impl Runtime {
    pub(super) fn validate_resource_shape(&self, k: u32) -> Result<(), RuntimeError> {
        contract::validate_shape(self, k).map_err(|e| RuntimeError::Verification(Box::new(e)))
    }
    pub(super) fn rf(&self, v: u64, k: u32, i: usize) -> Result<u64, RuntimeError> {
        self.record(v, k)?
            .fields
            .get(i)
            .copied()
            .flatten()
            .ok_or(RuntimeError::InvalidKind)
    }
    pub(super) fn ri(&self, v: u64, k: u32) -> Result<BigInt, RuntimeError> {
        Ok(self.get(self.rf(v, k, 0)?)?.clone())
    }
    fn rs(&self, v: u64, k: u32) -> Result<String, RuntimeError> {
        Ok(self.get_string(self.rf(v, k, 0)?)?.to_owned())
    }
    pub(super) fn wrapped_int(&mut self, k: u32, v: BigInt) -> Result<u64, RuntimeError> {
        let h = self.allocate(v)?;
        self.build_record(k, &[h])
    }
    pub(super) fn wrapped_string(&mut self, k: u32, v: String) -> Result<u64, RuntimeError> {
        let h = self.allocate_string(v)?;
        self.build_record(k, &[h])
    }
    pub(super) fn tagged(
        &mut self,
        k: u32,
        case: usize,
        payload: u64,
    ) -> Result<u64, RuntimeError> {
        let pk = self
            .variant_schema(k)?
            .cases
            .get(case)
            .and_then(|c| c.payload_kind)
            .ok_or(RuntimeError::InvalidKind)?;
        self.new_variant(k, case, payload, pk)
    }
    pub(super) fn failed(&mut self, out: u32, name: &str) -> Result<u64, RuntimeError> {
        let reason = self.payload_kind(out, 1)?;
        let case = self
            .variant_schema(reason)?
            .cases
            .iter()
            .position(|c| c.name == name)
            .ok_or(RuntimeError::InvalidKind)?;
        let issue = self.tagged(reason, case, 0)?;
        self.tagged(out, 1, issue)
    }
    pub(super) fn natural(&mut self, k: u32, n: usize) -> Result<u64, RuntimeError> {
        self.wrapped_int(k, BigInt::from(n))
    }
    pub(super) fn float(&self, v: u64, k: u32) -> Result<f64, RuntimeError> {
        Ok(f64::from_bits(
            self.ri(v, k)?.to_u64().ok_or(RuntimeError::InvalidKind)?,
        ))
    }
    pub(super) fn wrapped_float(&mut self, k: u32, f: f64) -> Result<u64, RuntimeError> {
        self.wrapped_int(k, BigInt::from(f.to_bits()))
    }
    pub(super) fn byte_data(&mut self, v: u64, k: u32) -> Result<Vec<u8>, RuntimeError> {
        self.validate_value(v, k)?;
        if self.display_type(k, "") != "Bytes" {
            return Err(RuntimeError::InvalidKind);
        }
        let length = self
            .byte_buffers
            .get(&v)
            .ok_or(RuntimeError::InvalidHandle)?
            .len();
        let mut bytes = self.vector(length)?;
        bytes.extend_from_slice(
            self.byte_buffers
                .get(&v)
                .ok_or(RuntimeError::InvalidHandle)?,
        );
        Ok(bytes)
    }
    pub(super) fn wrapped_bytes(&mut self, k: u32, bytes: &[u8]) -> Result<u64, RuntimeError> {
        let charge = bytes.len().checked_add(64).ok_or(RuntimeError::budget(
            "Bytes storage",
            self.heap_budget as u64,
            None,
        ))?;
        self.revised_charge(0, charge.saturating_add(144))?;
        let mut buffer = Vec::new();
        buffer
            .try_reserve_exact(bytes.len())
            .map_err(|_| RuntimeError::allocation("Bytes storage", Some(bytes.len() as u64)))?;
        buffer.extend_from_slice(bytes);
        let v = self.build_record(k, &[0])?;
        self.charged_bytes += charge;
        self.byte_buffers.insert(v, buffer.into());
        Ok(v)
    }
    pub(super) fn resource_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        contract::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        if let Some(op) = contract::OPERATIONS.iter().find(|o| o.code == code)
            && op.effects & !self.effect_frames.last().copied().unwrap_or(0) != 0
        {
            return Err(RuntimeError::Host(rava_host::HostError::effects(
                op.name,
                effect_names(op.effects),
                effect_names(self.effect_frames.last().copied().unwrap_or(0)),
            )));
        }
        let (a, ak) = args[0];
        let (b, bk) = args.get(1).copied().unwrap_or((0, 2));
        let (c, ck) = args.get(2).copied().unwrap_or((0, 2));
        match code {
            96..=100 => self.media_operation(code, args, out),
            101..=103 => self.provider_operation(code, args, out),
            104..=105 => self.intelligence_operation(code, args, out),
            106..=116 => self.mail_operation(code, args, out),
            33 => {
                self.temporary(self.get_string(a)?.len(), 1)?;
                let bytes = self.get_string(a)?.as_bytes().to_vec();
                self.wrapped_bytes(out, &bytes)
            }
            34 => {
                let bytes = self.byte_data(a, ak)?;
                match String::from_utf8(bytes) {
                    Ok(s) => {
                        let v = self.allocate_string(s)?;
                        self.tagged(out, 0, v)
                    }
                    Err(_) => self.failed(out, "MalformedUtf8"),
                }
            }
            35 => {
                let s = self.get_string(a)?;
                if s.is_empty()
                    || s.starts_with('/')
                    || s.contains(['\0', '\\', ':'])
                    || s.split('/').any(|p| p == "..")
                    || s.len() > 4096
                    || s.split('/').count() > 128
                {
                    return self.failed(out, "InvalidPath");
                }
                let path = s
                    .split('/')
                    .filter(|p| !p.is_empty() && *p != ".")
                    .collect::<Vec<_>>()
                    .join("/");
                if path.is_empty() {
                    return self.failed(out, "InvalidPath");
                }
                let v = self.wrapped_string(self.payload_kind(out, 0)?, path)?;
                self.tagged(out, 0, v)
            }
            36 | 37 => {
                let places = self.ri(b, bk)?.to_u32().ok_or(RuntimeError::budget(
                    "decimal places",
                    u32::MAX as u64,
                    self.ri(b, bk)?.to_u64(),
                ))?;
                if u64::from(places).saturating_mul(4) > self.limits.bits {
                    return Err(RuntimeError::budget(
                        "decimal places",
                        self.limits.bits / 4,
                        Some(places as u64),
                    ));
                }
                let scale = BigInt::from(10).pow(places);
                let original = self.get_number(a)?.clone();
                let scaled = &original * BigRational::from_integer(scale.clone());
                let q = scaled.numer() / scaled.denom();
                let rem = scaled.numer() % scaled.denom();
                let mode = self.variant(c, ck)?.case;
                let negative = scaled.is_negative();
                let step = if negative {
                    BigInt::from(-1)
                } else {
                    BigInt::from(1)
                };
                let change = match mode {
                    0 => false,
                    1 => negative && !rem.is_zero(),
                    2 => !negative && !rem.is_zero(),
                    3 => {
                        let twice = rem.abs() * 2;
                        twice > *scaled.denom()
                            || twice == *scaled.denom() && (&q % 2) != BigInt::zero()
                    }
                    _ => return Err(RuntimeError::InvalidKind),
                };
                let rounded = BigRational::new(if change { q + step } else { q }, scale);
                let v = self.allocate_number(rounded)?;
                if code == 36 {
                    Ok(v)
                } else {
                    self.build_record(out, &[a, v])
                }
            }
            38 => {
                let f = self.get_number(a)?.to_f64().unwrap_or(f64::INFINITY);
                if !f.is_finite() {
                    self.failed(out, "Overflow")
                } else {
                    let v = self.wrapped_float(self.payload_kind(out, 0)?, f)?;
                    self.tagged(out, 0, v)
                }
            }
            39 => {
                let f = self.float(a, ak)? + self.float(b, bk)?;
                self.wrapped_float(out, f)
            }
            40 => {
                let left = self.float(a, ak)?;
                let right = self.float(b, bk)?;
                let tol = self.float(c, ck)?;
                Ok(u64::from(
                    tol.is_finite()
                        && tol >= 0.0
                        && !left.is_nan()
                        && !right.is_nan()
                        && (left == right || (left - right).abs() <= tol),
                ))
            }
            41 => self.wrapped_int(out, self.get(a)?.clone()),
            42 => self.wrapped_int(out, self.ri(a, ak)?),
            43 => {
                let delta = self.ri(b, bk)? - self.ri(a, ak)?;
                if delta.is_negative() {
                    self.failed(out, "NegativeDuration")
                } else {
                    let v = self.wrapped_int(self.payload_kind(out, 0)?, delta)?;
                    self.tagged(out, 0, v)
                }
            }
            44 => self.wrapped_int(out, self.ri(a, ak)? + self.ri(b, bk)?),
            45..=47 => self.series_operation(code, args, out),
            48 => {
                let text = self.get_string(a)?.to_owned();
                let Ok(civil) = parse_civil(&text) else {
                    return self.failed(out, "InvalidCivilTime");
                };
                let text = format_civil(civil);
                let v = self.wrapped_string(self.payload_kind(out, 0)?, text)?;
                self.tagged(out, 0, v)
            }
            49 => self.calendar_operation(args, out),
            50 | 51 => self.batch_operation(code, args, out),
            63 => {
                let v = self.ri(a, ak)?;
                self.allocate(v)
            }
            52..=62 => self.host_operation(code, args, out),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    fn series_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let (a, ak) = args[0];
        let series_kind = self.payload_kind(out, 0)?;
        let list_kind = self.field_kind(series_kind, 0)?;
        let (_, event) = self.list_shape(list_kind)?;
        let list = if code == 45 { a } else { self.rf(a, ak, 0)? };
        let values = self.list_values(list, list_kind)?;
        let mut keyed = self.vector(values.len())?;
        let instant = self.field_kind(event, 0)?;
        let nat = self.field_kind(event, 1)?;
        for v in values {
            keyed.push((
                self.ri(self.rf(v, event, 0)?, instant)?,
                self.ri(self.rf(v, event, 1)?, nat)?,
                v,
            ));
        }
        if code == 45 {
            keyed.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
            if keyed
                .windows(2)
                .any(|w| w[0].0 == w[1].0 && w[0].1 == w[1].1)
            {
                return self.failed(out, "DuplicateEventKey");
            }
        } else {
            let end = self.ri(args[2].0, args[2].1)?;
            let start = if code == 46 {
                self.ri(args[1].0, args[1].1)?
            } else {
                &end - self.ri(args[1].0, args[1].1)?
            };
            if start > end {
                return self.failed(out, "ReversedBounds");
            }
            keyed.retain(|(at, _, _)| *at >= start && *at < end);
        }
        let list = self.build_list(
            list_kind,
            &keyed.into_iter().map(|(_, _, v)| v).collect::<Vec<_>>(),
        )?;
        let series = self.build_record(series_kind, &[list])?;
        self.tagged(out, 0, series)
    }
    fn indexed(&mut self, kind: u32, index: usize, value: u64) -> Result<u64, RuntimeError> {
        let ik = self.field_kind(kind, 0)?;
        let nat = self.natural(self.field_kind(ik, 0)?, index)?;
        let iv = self.build_record(ik, &[nat])?;
        self.build_record(kind, &[iv, value])
    }
    fn batch_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let (a, ak) = args[0];
        let (_, item) = self.list_shape(ak)?;
        let values = self.list_values(a, ak)?;
        let (pk, ek) = if code == 50 {
            (
                self.payload_kind(out, 0)?,
                self.field_kind(self.payload_kind(out, 1)?, 0)?,
            )
        } else {
            (self.field_kind(out, 0)?, self.field_kind(out, 1)?)
        };
        let mut yes = self.vector(values.len())?;
        let mut no = self.vector(values.len())?;
        for (index, value) in values.into_iter().enumerate() {
            let v = self.variant(value, item)?;
            let payload = v.payload.ok_or(RuntimeError::InvalidKind)?;
            if v.case == 0 {
                yes.push(if code == 50 {
                    payload
                } else {
                    self.indexed(self.list_shape(pk)?.1, index, payload)?
                });
            } else {
                no.push(self.indexed(self.list_shape(ek)?.1, index, payload)?);
            }
        }
        if code == 50 {
            if no.is_empty() {
                let values = self.build_list(pk, &yes)?;
                self.tagged(out, 0, values)
            } else {
                let failures = self.build_list(ek, &no)?;
                let issues = self.build_record(self.payload_kind(out, 1)?, &[failures])?;
                self.tagged(out, 1, issues)
            }
        } else {
            let yes = self.build_list(pk, &yes)?;
            let no = self.build_list(ek, &no)?;
            self.build_record(out, &[yes, no])
        }
    }
    fn calendar_operation(&mut self, args: &[(u64, u32)], out: u32) -> Result<u64, RuntimeError> {
        let (a, ak) = args[0];
        let (p, pk) = args[1];
        let (c, ck) = args[2];
        let version = self.get_string(self.rf(c, ck, 0)?)?;
        if version != "jiff-tzdb-0.1.8" {
            return self.failed(out, "UnknownVersion");
        }
        let zone = self.get_string(self.rf(c, ck, 2)?)?;
        let Some((name, data)) = jiff_tzdb::get(zone) else {
            return self.failed(out, "UnknownZone");
        };
        let tz = jiff::tz::TimeZone::tzif(name, data).map_err(|_| RuntimeError::InvalidKind)?;
        let dt = parse_civil(&self.rs(a, ak)?).map_err(|_| RuntimeError::InvalidKind)?;
        let gap = self
            .variant(self.rf(c, ck, 3)?, self.field_kind(ck, 3)?)?
            .case;
        let overlap = self
            .variant(self.rf(c, ck, 4)?, self.field_kind(ck, 4)?)?
            .case;
        let dt = match resolve_civil(&tz, dt, gap, overlap) {
            Ok(zoned) => zoned.datetime(),
            Err(reason) => return self.failed(out, reason),
        };
        let month = self.get(self.rf(p, pk, 0)?)?.to_i64();
        let days = self.get(self.rf(p, pk, 1)?)?.to_i64();
        let raw_nanos = self.get(self.rf(p, pk, 2)?)?;
        let nanos = (raw_nanos % BigInt::from(1_000_000_000)).to_i64();
        let seconds = (raw_nanos / BigInt::from(1_000_000_000)).to_i64();
        let (Some(month), Some(days), Some(nanos), Some(seconds)) = (month, days, nanos, seconds)
        else {
            return self.failed(out, "OutOfRange");
        };
        let months = jiff::Span::new().try_months(month);
        let Ok(months) = months else {
            return self.failed(out, "OutOfRange");
        };
        let Ok(after_month) = dt.checked_add(months) else {
            return self.failed(out, "OutOfRange");
        };
        let policy = self
            .variant(self.rf(c, ck, 5)?, self.field_kind(ck, 5)?)?
            .case;
        if policy == 0 && after_month.day() != dt.day() {
            return self.failed(out, "MonthEnd");
        }
        let delta = jiff::Span::new().try_days(days);
        let Ok(target) = delta.and_then(|d| after_month.checked_add(d)) else {
            return self.failed(out, "OutOfRange");
        };
        let resolved = match resolve_civil(&tz, target, gap, overlap) {
            Ok(value) => value,
            Err(reason) => return self.failed(out, reason),
        };
        let Ok(resolved) = resolved.checked_add(jiff::SignedDuration::new(seconds, nanos as i32))
        else {
            return self.failed(out, "OutOfRange");
        };
        let v = self.wrapped_string(
            self.payload_kind(out, 0)?,
            format_civil(resolved.datetime()),
        )?;
        self.tagged(out, 0, v)
    }
}
pub(super) fn resolve_civil(
    tz: &jiff::tz::TimeZone,
    dt: jiff::civil::DateTime,
    gap: usize,
    overlap: usize,
) -> Result<jiff::Zoned, &'static str> {
    let ambiguous = tz.to_ambiguous_zoned(dt);
    let (policy, issue) = match ambiguous.offset() {
        jiff::tz::AmbiguousOffset::Gap { .. } => (gap, "Gap"),
        jiff::tz::AmbiguousOffset::Fold { .. } => (overlap, "Overlap"),
        jiff::tz::AmbiguousOffset::Unambiguous { .. } => {
            return ambiguous.unambiguous().map_err(|_| "OutOfRange");
        }
    };
    match policy {
        0 => Err(issue),
        1 => ambiguous.earlier().map_err(|_| "OutOfRange"),
        2 => ambiguous.later().map_err(|_| "OutOfRange"),
        _ => Err("OutOfRange"),
    }
}
pub(super) fn format_civil(dt: jiff::civil::DateTime) -> String {
    let mut text = format!(
        "{}{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        if dt.year() < 0 { "-" } else { "" },
        dt.year().unsigned_abs(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    );
    if dt.subsec_nanosecond() != 0 {
        text.push_str(format!(".{:09}", dt.subsec_nanosecond()).trim_end_matches('0'));
    }
    text
}
pub(super) fn parse_civil(s: &str) -> Result<jiff::civil::DateTime, ()> {
    let (negative, s) = s.strip_prefix('-').map_or((false, s), |s| (true, s));
    let bytes = s.as_bytes();
    if bytes.len() < 19
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes
            .iter()
            .enumerate()
            .any(|(i, b)| ![4, 7, 10, 13, 16, 19].contains(&i) && !b.is_ascii_digit())
        || bytes.len() > 19 && (bytes[19] != b'.' || bytes.len() == 20 || bytes.len() > 29)
    {
        return Err(());
    }
    let n = |start, end| s[start..end].parse::<i16>().map_err(|_| ());
    let year = n(0, 4)? * if negative { -1 } else { 1 };
    let second = n(17, 19)?;
    if second == 60 {
        return Err(());
    }
    let fraction = if s.len() > 19 {
        let digits = &s[20..];
        digits.parse::<i32>().map_err(|_| ())? * 10i32.pow(9 - digits.len() as u32)
    } else {
        0
    };
    jiff::civil::DateTime::new(
        year,
        n(5, 7)? as i8,
        n(8, 10)? as i8,
        n(11, 13)? as i8,
        n(14, 16)? as i8,
        second as i8,
        fraction,
    )
    .map_err(|_| ())
}

impl Runtime {
    fn mutate_resource(
        &mut self,
        value: u64,
        kind: u32,
        field: usize,
        new: u64,
    ) -> Result<(), RuntimeError> {
        if self.role(kind) != 33 {
            return Err(RuntimeError::InvalidKind);
        }
        self.validate_value(new, self.field_kind(kind, field)?)?;
        let i = self.index(value)?;
        let Some(ManagedValue::Record(r)) = &mut self.slots[i].value else {
            return Err(RuntimeError::InvalidKind);
        };
        if r.kind != kind {
            return Err(RuntimeError::InvalidKind);
        }
        *r.fields.get_mut(field).ok_or(RuntimeError::InvalidKind)? = Some(new);
        Ok(())
    }
    fn task_resource(&self, value: u64, kind: u32) -> Result<(), RuntimeError> {
        if self.get(self.rf(value, kind, 0)?)? != &BigInt::from(self.task_id()) {
            return Err(RuntimeError::Host(rava_host::HostError::resource(
                "use task-local resource",
                self.display_type(kind, ""),
                "it belongs to another task",
                "Create and use this resource within the same task.",
            )));
        }
        Ok(())
    }
    pub(super) fn named_case(
        &mut self,
        kind: u32,
        name: &str,
        payload: u64,
    ) -> Result<u64, RuntimeError> {
        let case = self
            .variant_schema(kind)?
            .cases
            .iter()
            .position(|c| c.name == name)
            .ok_or(RuntimeError::InvalidKind)?;
        self.tagged(kind, case, payload)
    }
    pub(super) fn read_failure(
        &mut self,
        out: u32,
        issue: rava_host::ReadIssue,
    ) -> Result<u64, RuntimeError> {
        let kind = self.payload_kind(out, 1)?;
        let value = self.read_issue(kind, issue)?;
        self.tagged(out, 1, value)
    }
    pub(super) fn read_issue(
        &mut self,
        reason: u32,
        issue: rava_host::ReadIssue,
    ) -> Result<u64, RuntimeError> {
        if self.display_type(reason, "") != "FileReadIssue" {
            return Err(RuntimeError::InvalidKind);
        }
        self.validate_resource_shape(reason)?;
        use rava_host::ReadIssue::*;
        let name = match issue {
            Missing => "Missing",
            Denied => "Denied",
            TooLarge => "TooLarge",
            InvalidPath => "InvalidPath",
            Interrupted(bytes) => {
                let partial = self
                    .variant_schema(reason)?
                    .cases
                    .iter()
                    .find(|c| c.name == "Interrupted")
                    .and_then(|c| c.payload_kind)
                    .ok_or(RuntimeError::InvalidKind)?;
                let data = self.wrapped_bytes(self.field_kind(partial, 0)?, &bytes)?;
                let count = self.natural(self.field_kind(partial, 1)?, bytes.len())?;
                let p = self.build_record(partial, &[data, count])?;
                let e = self.named_case(reason, "Interrupted", p)?;
                return Ok(e);
            }
            Other(code) => return self.safe_issue(reason, code),
        };
        self.named_case(reason, name, 0)
    }
    pub(super) fn safe_issue(&mut self, reason: u32, code: &str) -> Result<u64, RuntimeError> {
        let safe = self
            .variant_schema(reason)?
            .cases
            .iter()
            .find(|c| c.name == "Other")
            .and_then(|c| c.payload_kind)
            .ok_or(RuntimeError::InvalidKind)?;
        let code = self.allocate_string(code.into())?;
        let diagnostic = self.build_record(safe, &[code])?;
        let issue = self.named_case(reason, "Other", diagnostic)?;
        Ok(issue)
    }
    pub(super) fn write_failure(
        &mut self,
        out: u32,
        issue: rava_host::WriteIssue,
    ) -> Result<u64, RuntimeError> {
        let reason = self.payload_kind(out, 1)?;
        let value = self.write_issue(reason, issue)?;
        self.tagged(out, 1, value)
    }
    pub(super) fn write_issue(
        &mut self,
        reason: u32,
        issue: rava_host::WriteIssue,
    ) -> Result<u64, RuntimeError> {
        if self.display_type(reason, "") != "FileWriteIssue" {
            return Err(RuntimeError::InvalidKind);
        }
        self.validate_resource_shape(reason)?;
        use rava_host::WriteIssue::*;
        let name = match issue {
            Denied => "Denied",
            AlreadyExists => "AlreadyExists",
            Conflict => "Conflict",
            TooLarge => "TooLarge",
            UnsupportedGuarantee => "UnsupportedGuarantee",
            Other(code) => return self.safe_issue(reason, code),
            Interrupted(state) => {
                let sk = self
                    .variant_schema(reason)?
                    .cases
                    .iter()
                    .find(|c| c.name == "Interrupted")
                    .and_then(|c| c.payload_kind)
                    .ok_or(RuntimeError::InvalidKind)?;
                let state = match state {
                    rava_host::WriteState::NoWrite => self.named_case(sk, "NoWrite", 0)?,
                    rava_host::WriteState::CommitUnknown => {
                        self.named_case(sk, "CommitUnknown", 0)?
                    }
                    rava_host::WriteState::PartialWrite {
                        byte_count,
                        content_hash,
                    } => {
                        let pk = self.payload_kind(sk, 1)?;
                        let count = self.natural(self.field_kind(pk, 0)?, byte_count)?;
                        let hash = self.allocate_string(content_hash)?;
                        let partial = self.build_record(pk, &[count, hash])?;
                        self.named_case(sk, "PartialWrite", partial)?
                    }
                };
                let e = self.named_case(reason, "Interrupted", state)?;
                return Ok(e);
            }
        };
        self.named_case(reason, name, 0)
    }
    pub(super) fn file_receipt(
        &mut self,
        kind: u32,
        receipt: rava_host::Receipt,
    ) -> Result<u64, RuntimeError> {
        if self.display_type(kind, "") != "WriteReceipt" {
            return Err(RuntimeError::InvalidKind);
        }
        self.validate_resource_shape(kind)?;
        let path = self.wrapped_string(self.field_kind(kind, 0)?, receipt.path)?;
        let count = self.natural(self.field_kind(kind, 1)?, receipt.byte_count)?;
        let hash = self.allocate_string(receipt.content_hash)?;
        let persistence = self.tagged(
            self.field_kind(kind, 3)?,
            match receipt.persistence {
                rava_host::Persistence::Accepted => 0,
                rava_host::Persistence::Written => 1,
                rava_host::Persistence::Durable => 2,
            },
            0,
        )?;
        self.build_record(
            kind,
            &[path, count, hash, persistence, u64::from(receipt.atomic)],
        )
    }
    fn stream_new(&mut self, out: u32, items: u64, grant: i64) -> Result<u64, RuntimeError> {
        let task = self.allocate(BigInt::from(self.task_id()))?;
        let grant = self.allocate(BigInt::from(grant))?;
        let none = self.tagged(self.field_kind(out, 4)?, 1, 0)?;
        self.revised_charge(0, 64 + 256)?;
        let stream = self.build_record(out, &[task, items, 0, grant, none])?;
        self.charged_bytes += 64;
        self.open_streams.insert(stream);
        Ok(stream)
    }
    fn host_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        use rava_host::Kind;
        let (a, ak) = args[0];
        let (b, bk) = args.get(1).copied().unwrap_or((0, 2));
        match code {
            52 => {
                let grant = self.grant_value(b, bk, Kind::State)?;
                self.host.new_cell(grant).map_err(RuntimeError::Host)?;
                let result = (|| {
                    let task = self.allocate(BigInt::from(self.task_id()))?;
                    let id = self.rf(b, bk, 0)?;
                    self.build_record(out, &[task, id, a])
                })();
                match result {
                    Ok(cell) => {
                        self.cell_grants.insert(cell, grant);
                        Ok(cell)
                    }
                    Err(error) => {
                        self.host.release_cell(grant);
                        Err(error)
                    }
                }
            }
            53 | 54 => {
                self.task_resource(a, ak)?;
                let number = self
                    .get(self.rf(a, ak, 1)?)?
                    .to_u128()
                    .ok_or(RuntimeError::InvalidKind)?;
                self.grant_number(number, Kind::State)?;
                if code == 53 {
                    self.rf(a, ak, 2)
                } else {
                    self.mutate_resource(a, ak, 2, b)?;
                    Ok(0)
                }
            }
            55 => {
                let result = self
                    .grant_value(a, ak, Kind::Clock)
                    .and_then(|g| self.host.now(g).map_err(RuntimeError::Host));
                match result {
                    Ok(n) => {
                        let v = self.wrapped_int(self.payload_kind(out, 0)?, BigInt::from(n))?;
                        self.tagged(out, 0, v)
                    }
                    Err(_) => self.failed(out, "Unavailable"),
                }
            }
            56 => {
                let path = self.rs(a, ak)?;
                let result = match self.grant_value(b, bk, Kind::FileRead) {
                    Ok(g) => self.host.read_bounded(
                        g,
                        &path,
                        self.heap_budget
                            .saturating_sub(self.charged_bytes)
                            .saturating_sub(self.collection_temporary)
                            / 4,
                    ),
                    Err(_) => Err(rava_host::ReadIssue::Denied),
                };
                match result {
                    Ok(bytes) => {
                        self.temporary(bytes.len(), 1)?;
                        let v = self.wrapped_bytes(self.payload_kind(out, 0)?, &bytes)?;
                        self.tagged(out, 0, v)
                    }
                    Err(e) => self.read_failure(out, e),
                }
            }
            62 => {
                let path = self.rs(a, ak)?;
                let result = match self.grant_value(b, bk, Kind::FileRead) {
                    Ok(g) => self.host.open_stream(g, &path),
                    Err(_) => Err(rava_host::ReadIssue::Denied),
                };
                match result {
                    Ok(token) => {
                        let sk = self.payload_kind(out, 0)?;
                        let list = self.tagged(self.field_kind(sk, 1)?, 0, 0)?;
                        let grant = self.ri(b, bk)?.to_i64().ok_or(RuntimeError::InvalidKind)?;
                        let stream = self.stream_new(sk, list, grant)?;
                        self.stream_handles.insert(stream, token);
                        self.tagged(out, 0, stream)
                    }
                    Err(e) => self.read_failure(out, e),
                }
            }
            57 | 58 => {
                let bytes = self.byte_data(a, ak)?;
                let path = self.rs(b, bk)?;
                let (gv, gk) = args[if code == 57 { 2 } else { 3 }];
                let expected = if code == 58 {
                    Some(self.get_string(args[2].0)?.to_owned())
                } else {
                    None
                };
                if self.task_cancellation().is_cancelled() {
                    return Err(RuntimeError::TaskCancelled);
                }
                let result = match self.grant_value(gv, gk, Kind::FileWrite) {
                    Ok(g) => {
                        let context = self.task_context.clone();
                        match self.files_call(4096, |host, budget| {
                            host.save_in_task_bounded(
                                g,
                                &path,
                                &bytes,
                                expected.as_deref(),
                                context.as_ref(),
                                budget,
                            )
                        })? {
                            Ok(result) => result,
                            Err(rava_host::files::Issue::Interrupted(_)) => Err(
                                rava_host::WriteIssue::Interrupted(rava_host::WriteState::NoWrite),
                            ),
                            Err(_) => Err(rava_host::WriteIssue::Denied),
                        }
                    }
                    Err(_) => Err(rava_host::WriteIssue::Denied),
                };
                match result {
                    Ok(r) => {
                        let rk = self.payload_kind(out, 0)?;
                        let count = self.natural(self.field_kind(rk, 1)?, r.byte_count)?;
                        let hash = self.allocate_string(r.content_hash)?;
                        let persistence = self.tagged(
                            self.field_kind(rk, 3)?,
                            match r.persistence {
                                rava_host::Persistence::Accepted => 0,
                                rava_host::Persistence::Written => 1,
                                rava_host::Persistence::Durable => 2,
                            },
                            0,
                        )?;
                        let receipt = self.build_record(
                            rk,
                            &[b, count, hash, persistence, u64::from(r.atomic)],
                        )?;
                        self.tagged(out, 0, receipt)
                    }
                    Err(e) => self.write_failure(out, e),
                }
            }
            59 => {
                let items = self.rf(a, ak, 0)?;
                let stream = self.stream_new(self.payload_kind(out, 0)?, items, -1)?;
                self.tagged(out, 0, stream)
            }
            60 => {
                self.task_resource(a, ak)?;
                if self.rf(a, ak, 2)? != 0 {
                    return self.failed(out, "Closed");
                }
                if self.task_cancellation().is_cancelled() {
                    return self.failed(out, "Interrupted");
                }
                let grant = self
                    .get(self.rf(a, ak, 3)?)?
                    .to_i64()
                    .ok_or(RuntimeError::InvalidKind)?;
                if grant >= 0 && self.grant_number(grant as u128, Kind::FileRead).is_err() {
                    return self.failed(out, "Denied");
                }
                if let Some(token) = self.stream_handles.get(&a).copied() {
                    let option = self.payload_kind(out, 0)?;
                    let allowance = self
                        .heap_budget
                        .saturating_sub(self.charged_bytes)
                        .saturating_sub(self.collection_temporary)
                        / 4;
                    let pulled = self.host.next_bounded(token, allowance);
                    return match pulled {
                        Ok(Some(bytes)) => {
                            self.temporary(bytes.len(), 1)?;
                            let value =
                                self.wrapped_bytes(self.payload_kind(option, 0)?, &bytes)?;
                            let item = self.tagged(option, 0, value)?;
                            self.tagged(out, 0, item)
                        }
                        Ok(None) => {
                            let item = self.tagged(option, 1, 0)?;
                            self.tagged(out, 0, item)
                        }
                        Err(e) => self.failed(
                            out,
                            match e {
                                rava_host::PullIssue::Closed => "Closed",
                                rava_host::PullIssue::Denied => "Denied",
                                rava_host::PullIssue::Interrupted => "Interrupted",
                            },
                        ),
                    };
                }
                let list = self.rf(a, ak, 1)?;
                let lk = self.field_kind(ak, 1)?;
                let item = self.variant(list, lk)?;
                let option = self.payload_kind(out, 0)?;
                let next = if item.case == 0 {
                    self.tagged(option, 1, 0)?
                } else {
                    let link = item.payload.ok_or(RuntimeError::InvalidKind)?;
                    let link_kind = self.payload_kind(lk, 1)?;
                    let head = self.rf(link, link_kind, 0)?;
                    let tail = self.rf(link, link_kind, 1)?;
                    self.mutate_resource(a, ak, 1, tail)?;
                    self.tagged(option, 0, head)?
                };
                self.tagged(out, 0, next)
            }
            61 => {
                self.task_resource(a, ak)?;
                if self.rf(a, ak, 2)? != 0 {
                    return Err(RuntimeError::Host(rava_host::HostError::resource(
                        "close stream",
                        "Stream",
                        "the owner was already consumed",
                        "Close a stream once through its remaining owner.",
                    )));
                }
                if !self.open_streams.remove(&a) {
                    return Err(RuntimeError::InvalidHandle);
                }
                self.charged_bytes -= 64;
                self.mutate_resource(a, ak, 2, 1)?;
                let empty = self.tagged(self.field_kind(ak, 1)?, 0, 0)?;
                self.mutate_resource(a, ak, 1, empty)?;
                let closed = if let Some(token) = self.stream_handles.remove(&a) {
                    self.host.close_stream(token)
                } else {
                    self.host.close_memory_stream()
                };
                if closed.is_err() {
                    self.failed(out, "Failed")
                } else {
                    self.tagged(out, 0, 0)
                }
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}

impl Runtime {
    pub fn effect_enter(&mut self, effects: u16) -> Result<(), RuntimeError> {
        if effects & !rava_core::KNOWN_EFFECT_BITS != 0
            || self.effect_frames.len() >= self.limits.frames
            || self.effect_frames.last().is_some_and(|e| effects & !e != 0)
        {
            return Err(RuntimeError::InvalidKind);
        }
        self.effect_frames.push(effects);
        Ok(())
    }
    pub fn effect_exit(&mut self) -> Result<(), RuntimeError> {
        self.effect_frames.pop().ok_or(RuntimeError::MissingFrame)?;
        Ok(())
    }
    pub fn transferable(&mut self, value: u64, kind: u32) -> Result<bool, RuntimeError> {
        self.validate_value(value, kind)?;
        if !records::managed(kind) {
            return Ok(true);
        }
        let graph = self.reachable(value, None)?;
        for h in graph {
            let k = self.actual_kind(h)?;
            let n = self.display_type(k, "");
            if self.semantic_transfer_allowed(k).map_or_else(
                || n.starts_with("Cell of ") || n.starts_with("Stream of "),
                |allowed| !allowed,
            ) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    const R: u32 = RECORD_KIND_BASE;
    const V: u32 = VARIANT_KIND_BASE;
    fn role(r: &mut Runtime, kind: u32, role: u32, label: &str) {
        r.type_role(kind, role).unwrap();
        for c in label.chars() {
            r.type_label(kind, c as u32).unwrap();
        }
    }
    fn record(r: &mut Runtime, kind: u32, name: &str, fields: &[(&str, u32)]) {
        r.schema_begin(kind, fields.len()).unwrap();
        for c in name.chars() {
            r.schema_name(kind, None, c as u32).unwrap();
        }
        for (i, (name, ty)) in fields.iter().enumerate() {
            r.schema_field(kind, i, *ty).unwrap();
            for c in name.chars() {
                r.schema_name(kind, Some(i), c as u32).unwrap();
            }
        }
    }
    fn variant(r: &mut Runtime, kind: u32, name: &str, fields: &[(&str, u32)]) {
        r.variant_schema_begin(kind, fields.len()).unwrap();
        for c in name.chars() {
            r.variant_schema_name(kind, None, c as u32).unwrap();
        }
        for (i, (name, ty)) in fields.iter().enumerate() {
            r.variant_schema_case(kind, i, *ty).unwrap();
            for c in name.chars() {
                r.variant_schema_name(kind, Some(i), c as u32).unwrap();
            }
        }
    }
    fn stream_runtime() -> (Runtime, u64) {
        let mut r = Runtime::default();
        record(
            &mut r,
            R,
            "Stream",
            &[
                ("_task", 0),
                ("_items", V),
                ("_closed", 1),
                ("_grant", 0),
                ("_failure", V + 1),
            ],
        );
        record(&mut r, R + 1, "Pair", &[("left", 0), ("right", V)]);
        variant(&mut r, V, "List", &[("Empty", NO_PAYLOAD), ("Cons", R + 1)]);
        variant(
            &mut r,
            V + 1,
            "Option",
            &[("Present", 0), ("Absent", NO_PAYLOAD)],
        );
        variant(&mut r, V + 2, "CloseIssue", &[("Failed", NO_PAYLOAD)]);
        variant(
            &mut r,
            V + 3,
            "Outcome",
            &[("Perfect", 2), ("Imperfect", V + 2)],
        );
        role(&mut r, R, 33, "Stream of Int because Int");
        role(&mut r, R + 1, 3, "Pair of Int and (List of Int)");
        role(&mut r, V, 4, "List of Int");
        role(&mut r, V + 1, 1, "Option of Int");
        role(&mut r, V + 2, 35, "CloseIssue");
        role(&mut r, V + 3, 2, "Outcome of Unit because CloseIssue");
        r.seal_schemas().unwrap();
        r.host = rava_host::Host::memory();
        r.enter().unwrap();
        let empty = r.tagged(V, 0, 0).unwrap();
        let stream = r.stream_new(R, empty, -1).unwrap();
        (r, stream)
    }
    #[test]
    fn normal_completion_rejects_live_and_collected_unclosed_streams() {
        let (mut live, stream) = stream_runtime();
        live.leave(stream, R).unwrap();
        assert!(
            matches!(live.finish(0, 2), Err(RuntimeError::Host(message)) if message.to_string().contains("unclosed stream"))
        );
        let (mut collected, _) = stream_runtime();
        collected.leave(0, 2).unwrap();
        assert!(collected.open_streams.is_empty());
        assert!(
            matches!(collected.finish(0, 2), Err(RuntimeError::Host(message)) if message.to_string().contains("unclosed stream"))
        );
    }
    #[test]
    fn explicit_close_settles_ownership_through_both_outcomes() {
        for fail in [false, true] {
            let (mut r, stream) = stream_runtime();
            if fail {
                r.host.inject(rava_host::Fault::Close).unwrap();
            }
            let result = r.host_operation(61, &[(stream, R)], V + 3).unwrap();
            assert_eq!(r.variant(result, V + 3).unwrap().case, usize::from(fail));
            assert!(r.host_operation(61, &[(stream, R)], V + 3).is_err());
            r.leave(0, 2).unwrap();
            assert_eq!(r.finish(0, 2).unwrap(), "");
        }
    }
}
