//! Public time values, pinned calendars and scheduler-aware clocks (Design 126).
use super::time_text::{self as text, Issue};
use super::*;
use num_traits::{ToPrimitive, Zero};
use rava_host::{
    Kind,
    time::{Failure, Issue as TimerIssue, Schedule},
};

impl Runtime {
    fn time_render(
        &mut self,
        mut emit: impl FnMut(&mut dyn std::fmt::Write) -> std::fmt::Result,
    ) -> Result<u64, RuntimeError> {
        struct Count(usize);
        impl std::fmt::Write for Count {
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                self.0 = self.0.checked_add(s.len()).ok_or(std::fmt::Error)?;
                Ok(())
            }
        }
        self.numeric_poll()?;
        let mut counter = Count(0);
        emit(&mut counter).map_err(|_| RuntimeError::InvalidKind)?;
        let n = counter.0;
        if n > self.budgets.string_bytes {
            return Err(RuntimeError::budget(
                "String bytes",
                self.budgets.string_bytes as u64,
                Some(n as u64),
            ));
        }
        if self.live >= self.limits.values {
            return Err(RuntimeError::budget(
                "live managed values",
                self.limits.values as u64,
                Some(self.live as u64 + 1),
            ));
        }
        self.revised_charge(
            0,
            n.checked_mul(2)
                .and_then(|n| n.checked_add(128))
                .ok_or(RuntimeError::InvalidKind)?,
        )?;
        self.codec_work(n)?;
        self.numeric_poll()?;
        let mut result = String::new();
        result
            .try_reserve_exact(n)
            .map_err(|_| RuntimeError::allocation("time text", Some(n as u64)))?;
        emit(&mut result).map_err(|_| RuntimeError::InvalidKind)?;
        self.numeric_poll()?;
        if result.len() != n || result.capacity() > n {
            return Err(RuntimeError::InvalidKind);
        }
        self.allocate_string(result)
    }
    fn time_text_issue(&mut self, out: u32, issue: Issue) -> Result<u64, RuntimeError> {
        let k = self.payload_kind(out, 1)?;
        let (case, payload) = match issue {
            Issue::Cancelled => return Err(RuntimeError::TaskCancelled),
            Issue::Unexpected(at) => {
                let uk = self.payload_kind(k, 0)?;
                let index = self.field_kind(uk, 0)?;
                let n = self.natural(self.field_kind(index, 0)?, at)?;
                let i = self.build_record(index, &[n])?;
                let u = self.build_record(uk, &[i])?;
                (0, u)
            }
            Issue::LeapSecond => (1, 0),
            Issue::OutOfRange => (2, 0),
        };
        let issue = self.tagged(k, case, payload)?;
        self.tagged(out, 1, issue)
    }
    fn timer_issue(&mut self, out: u32, issue: TimerIssue) -> Result<u64, RuntimeError> {
        self.failed(
            out,
            match issue {
                TimerIssue::Denied => "Denied",
                TimerIssue::Unavailable => "Unavailable",
                TimerIssue::Cancelled => "Cancelled",
                TimerIssue::InvalidLimit => "InvalidLimit",
            },
        )
    }
    fn time_int(&self, arg: (u64, u32), field: usize) -> Result<&BigInt, RuntimeError> {
        self.get(self.rf(arg.0, arg.1, field)?)
    }
    fn time_unsigned(&self, arg: (u64, u32), field: usize) -> Result<u64, RuntimeError> {
        self.time_int(arg, field)?
            .to_u64()
            .ok_or(RuntimeError::InvalidKind)
    }
    fn civil_date_value(&self, arg: (u64, u32)) -> Result<jiff::civil::Date, RuntimeError> {
        text::date(
            self.time_int(arg, 0)?
                .to_i64()
                .ok_or(RuntimeError::InvalidKind)?,
        )
        .map_err(|_| RuntimeError::InvalidKind)
    }
    fn time_civil(&self, arg: (u64, u32)) -> Result<jiff::civil::DateTime, RuntimeError> {
        resources::parse_civil(self.get_string(self.rf(arg.0, arg.1, 0)?)?)
            .map_err(|_| RuntimeError::InvalidKind)
    }
    fn time_date_result(&mut self, out: u32, date: jiff::civil::Date) -> Result<u64, RuntimeError> {
        let d = self.wrapped_int(
            self.payload_kind(out, 0)?,
            BigInt::from(text::ordinal(date.year().into(), date.month(), date.day())),
        )?;
        self.tagged(out, 0, d)
    }
    fn time_zone(&mut self, zone: &str) -> Result<Option<jiff::tz::TimeZone>, RuntimeError> {
        let Some((name, data)) = jiff_tzdb::get(zone) else {
            return Ok(None);
        };
        let scratch = data
            .len()
            .checked_mul(32)
            .and_then(|n| n.checked_add(65536))
            .ok_or(RuntimeError::InvalidKind)?;
        self.temporary(scratch, 1)?;
        self.codec_work(data.len())?;
        self.numeric_poll()?;
        let zone = jiff::tz::TimeZone::tzif(name, data).map_err(|_| RuntimeError::InvalidKind)?;
        self.numeric_poll()?;
        Ok(Some(zone))
    }
    pub(super) fn time_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::time::validate_operation(
            self,
            code,
            &args.iter().map(|p| p.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let op = &rava_core::time::OPERATIONS[(code - 358) as usize];
        let allowed = self.effect_frames.last().copied().unwrap_or(0);
        if op.effects & !allowed != 0 {
            return Err(RuntimeError::Host(rava_host::HostError::effects(
                op.name,
                effect_names(op.effects),
                effect_names(allowed),
            )));
        }
        self.tick()?;
        if code <= 363 {
            return self.time_clock(code, args, out);
        }
        if (364..=366).contains(&code) {
            return self.time_calendar(code, args, out);
        }
        match code {
            367 => {
                let s = self.get_string(args[0].0)?;
                let n = s.len();
                self.codec_work(n)?;
                match text::parse_date(self.get_string(args[0].0)?) {
                    Ok(d) => self.time_date_result(out, d),
                    Err(_) => self.failed(out, "InvalidCivilTime"),
                }
            }
            368 => {
                let y = self
                    .get(args[0].0)?
                    .to_i16()
                    .filter(|y| (-9999..=9999).contains(y));
                let Some(y) = y else {
                    return self.failed(out, "OutOfRange");
                };
                let m = self.time_int(args[1], 0)?.to_i8();
                let d = self.time_int(args[2], 0)?.to_i8();
                let date = m
                    .zip(d)
                    .and_then(|(m, d)| jiff::civil::Date::new(y, m, d).ok());
                match date {
                    Some(date) => self.time_date_result(out, date),
                    None => self.failed(out, "InvalidCivilTime"),
                }
            }
            369 => {
                let d = self.time_civil(args[0])?.date();
                self.wrapped_int(
                    out,
                    BigInt::from(text::ordinal(d.year().into(), d.month(), d.day())),
                )
            }
            370 | 371 => {
                let civil = if code == 370 {
                    Some(self.time_civil(args[0])?)
                } else {
                    None
                };
                let d = match civil {
                    Some(dt) => dt.date(),
                    None => self.civil_date_value(args[0])?,
                };
                let mut values = [0u64; 7];
                values[0] = self.allocate(BigInt::from(d.year()))?;
                values[1] = self.natural(self.field_kind(out, 1)?, d.month() as usize)?;
                values[2] = self.natural(self.field_kind(out, 2)?, d.day() as usize)?;
                if let Some(c) = civil {
                    for (n, v) in [
                        c.hour() as usize,
                        c.minute() as usize,
                        c.second() as usize,
                        c.subsec_nanosecond() as usize,
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        values[n + 3] = self.natural(self.field_kind(out, n + 3)?, v)?;
                    }
                }
                self.build_record(out, &values[..if civil.is_some() { 7 } else { 3 }])
            }
            372 => {
                let d = self.civil_date_value(args[0])?;
                self.tagged(
                    out,
                    (text::ordinal(d.year().into(), d.month(), d.day()) + 3).rem_euclid(7) as usize,
                    0,
                )
            }
            373 => {
                let a = self.civil_date_value(args[0])?;
                let b = self.civil_date_value(args[1])?;
                self.allocate(BigInt::from(
                    text::ordinal(b.year().into(), b.month(), b.day())
                        - text::ordinal(a.year().into(), a.month(), a.day()),
                ))
            }
            374 => {
                let start = self.civil_date_value(args[0])?;
                let months = self.get(args[1].0)?.to_i64();
                let days = self.get(args[2].0)?.to_i64();
                let (Some(months), Some(days)) = (months, days) else {
                    return self.failed(out, "OutOfRange");
                };
                let after = jiff::Span::new()
                    .try_months(months)
                    .and_then(|span| start.checked_add(span));
                let Ok(after) = after else {
                    return self.failed(out, "OutOfRange");
                };
                if self.variant(args[3].0, args[3].1)?.case == 0 && after.day() != start.day() {
                    return self.failed(out, "MonthEnd");
                }
                let result = jiff::Span::new()
                    .try_days(days)
                    .and_then(|span| after.checked_add(span));
                match result {
                    Ok(d) => self.time_date_result(out, d),
                    Err(_) => self.failed(out, "OutOfRange"),
                }
            }
            375 => {
                let n = self.time_int(args[0], 0)?.to_i128();
                let Some(n) = n else {
                    return self.time_text_issue(out, Issue::OutOfRange);
                };
                match text::instant_parts(n) {
                    Ok((d, rest)) => {
                        let value = self.time_render(|w| text::write_instant(d, rest, w))?;
                        self.tagged(out, 0, value)
                    }
                    Err(e) => self.time_text_issue(out, e),
                }
            }
            376 => {
                let n = self.get_string(args[0].0)?.len();
                self.codec_work(n)?;
                match text::parse_instant(self.get_string(args[0].0)?) {
                    Ok(n) => {
                        let n = self.wrapped_int(self.payload_kind(out, 0)?, BigInt::from(n))?;
                        self.tagged(out, 0, n)
                    }
                    Err(e) => self.time_text_issue(out, e),
                }
            }
            377 => {
                let dt = self.time_civil(args[0])?;
                self.time_render(|w| text::write_civil(dt, w))
            }
            378 => {
                let d = self.civil_date_value(args[0])?;
                self.time_render(|w| text::write_date(d, w))
            }
            379 => self.time_render_duration(args[0]),
            380 => self.time_parse_duration(args[0].0, out),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    fn time_calendar(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let zone_handle = if code == 364 {
            args[0].0
        } else {
            let (c, ck) = args[1];
            if self.get_string(self.rf(c, ck, 0)?)? != "jiff-tzdb-0.1.8" {
                return self.failed(out, "UnknownVersion");
            }
            self.rf(c, ck, 2)?
        };
        let n = self.get_string(zone_handle)?.len();
        self.temporary(n, 1)?;
        self.codec_work(n)?;
        let zone = self.get_string(zone_handle)?.to_owned();
        let Some(tz) = self.time_zone(&zone)? else {
            return self.failed(out, "UnknownZone");
        };
        if code == 364 {
            let k = self.payload_kind(out, 0)?;
            let version = self.allocate_string("jiff-tzdb-0.1.8".into())?;
            let calendar = self.tagged(self.field_kind(k, 1)?, 0, 0)?;
            let value = self.build_record(
                k,
                &[
                    version, calendar, args[0].0, args[1].0, args[2].0, args[3].0,
                ],
            )?;
            return self.tagged(out, 0, value);
        }
        if code == 365 {
            let n = self.time_int(args[0], 0)?.to_i128();
            let timestamp = n.and_then(|n| jiff::Timestamp::from_nanosecond(n).ok());
            let Some(ts) = timestamp else {
                return self.failed(out, "OutOfRange");
            };
            let dt = ts.to_zoned(tz).datetime();
            self.numeric_poll()?;
            let string = self.time_render(|w| text::write_civil(dt, w))?;
            let value = self.build_record(self.payload_kind(out, 0)?, &[string])?;
            return self.tagged(out, 0, value);
        }
        let (c, ck) = args[1];
        let dt = self.time_civil(args[0])?;
        let gap = self
            .variant(self.rf(c, ck, 3)?, self.field_kind(ck, 3)?)?
            .case;
        let overlap = self
            .variant(self.rf(c, ck, 4)?, self.field_kind(ck, 4)?)?
            .case;
        let result = resources::resolve_civil(&tz, dt, gap, overlap);
        self.numeric_poll()?;
        match result {
            Ok(zoned) => {
                let value = self.wrapped_int(
                    self.payload_kind(out, 0)?,
                    BigInt::from(zoned.timestamp().as_nanosecond()),
                )?;
                self.tagged(out, 0, value)
            }
            Err(issue) => self.failed(out, issue),
        }
    }
    fn time_render_duration(&mut self, arg: (u64, u32)) -> Result<u64, RuntimeError> {
        let bits = self.time_int(arg, 0)?.bits();
        self.numeric_bits(bits)?;
        self.numeric_scratch(bits, 10)?;
        self.codec_work(
            usize::try_from(bits.saturating_mul(bits).div_ceil(64).max(1))
                .map_err(|_| RuntimeError::InvalidKind)?,
        )?;
        let maximum = usize::try_from(bits / 3 + 512).map_err(|_| RuntimeError::InvalidKind)?;
        self.temporary(maximum, 2)?;
        let mut rest = self.time_int(arg, 0)?.clone();
        if rest.sign() == num_bigint::Sign::Minus {
            return Err(RuntimeError::InvalidKind);
        }
        let mut parts: [BigInt; 8] = std::array::from_fn(|_| BigInt::zero());
        for (i, (_, scale)) in text::UNITS.into_iter().enumerate() {
            self.numeric_poll()?;
            parts[i] = &rest / scale;
            rest %= scale;
        }
        self.time_render(|w| {
            let mut any = false;
            for (value, (unit, _)) in parts.iter().zip(text::UNITS) {
                if !value.is_zero() {
                    if any {
                        w.write_char(' ')?;
                    }
                    write!(
                        w,
                        "{value} {unit}{}",
                        if value == &BigInt::from(1) { "" } else { "s" }
                    )?;
                    any = true;
                }
            }
            if !any {
                w.write_str("0 seconds")?;
            }
            Ok(())
        })
    }
    fn time_parse_duration(&mut self, handle: u64, out: u32) -> Result<u64, RuntimeError> {
        let n = self.get_string(handle)?.len();
        self.codec_work(n)?;
        let cancellation = self.task_cancellation();
        let mut cursor = 0;
        loop {
            self.numeric_poll()?;
            match text::duration_term_with(self.get_string(handle)?, &mut cursor, || {
                cancellation.is_cancelled()
            }) {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(e) => return self.time_text_issue(out, e),
            }
        }
        self.temporary(n, 1)?;
        let source = self.get_string(handle)?.to_owned();
        let mut sum = BigInt::zero();
        cursor = 0;
        let scratch_base = self.collection_temporary;
        while let Some((digits, scale)) =
            text::duration_term_with(&source, &mut cursor, || cancellation.is_cancelled()).map_err(
                |e| {
                    if e == Issue::Cancelled {
                        RuntimeError::TaskCancelled
                    } else {
                        RuntimeError::InvalidKind
                    }
                },
            )?
        {
            self.numeric_poll()?;
            let mut first = digits.len();
            for (i, b) in digits.bytes().enumerate() {
                if i.is_multiple_of(4096) {
                    self.numeric_poll()?;
                }
                if b != b'0' {
                    first = i;
                    break;
                }
            }
            let significant = &digits[first..];
            // Lower bound rejects oversized decimal input before arbitrary-precision parsing.
            let lower = (significant.len().saturating_sub(1) as u64).saturating_mul(3321) / 1000;
            self.numeric_bits(lower)?;
            let upper = (significant.len() as u64)
                .saturating_mul(3322)
                .div_ceil(1000)
                + 50;
            self.collection_temporary = scratch_base;
            self.numeric_scratch(upper.max(sum.bits() + 1), 4)?;
            self.codec_work(
                significant
                    .len()
                    .saturating_mul(significant.len())
                    .div_ceil(16)
                    .max(1),
            )?;
            let value = if significant.is_empty() {
                BigInt::zero()
            } else {
                BigInt::parse_bytes(significant.as_bytes(), 10).ok_or(RuntimeError::InvalidKind)?
            };
            self.numeric_poll()?;
            self.numeric_bits(value.bits())?;
            let term = value * scale;
            self.numeric_bits(term.bits())?;
            sum += term;
            self.numeric_bits(sum.bits())?;
        }
        let value = self.wrapped_int(self.payload_kind(out, 0)?, sum)?;
        self.tagged(out, 0, value)
    }
    fn time_clock(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let grant_arg = *args.last().ok_or(RuntimeError::InvalidKind)?;
        let grant = match self.grant_value(grant_arg.0, grant_arg.1, Kind::Clock) {
            Ok(g) => g,
            Err(_) => return self.timer_issue(out, TimerIssue::Denied),
        };
        let cancellation = self.task_cancellation();
        let result_kind = self.payload_kind(out, 0)?;
        if code == 358 {
            return match self.host.stopwatch(grant, &cancellation) {
                Ok(w) => {
                    let domain = self.allocate(BigInt::from(w.domain))?;
                    let instant = self.allocate(BigInt::from(w.instant))?;
                    let v = self.build_record(result_kind, &[domain, instant])?;
                    self.tagged(out, 0, v)
                }
                Err(e) => self.timer_issue(out, e),
            };
        }
        if code == 359 {
            let watch = rava_host::Deadline {
                domain: self.time_unsigned(args[0], 0)?,
                instant: self.time_unsigned(args[0], 1)?,
            };
            return match self.host.elapsed(grant, watch, &cancellation) {
                Ok(n) => {
                    let v = self.wrapped_int(result_kind, BigInt::from(n))?;
                    self.tagged(out, 0, v)
                }
                Err(e) => self.timer_issue(out, e),
            };
        }
        if code == 362 {
            let interval = self.time_int(args[0], 0)?.to_u64();
            let skip = self.variant(args[1].0, args[1].1)?.case == 0;
            return match self.host.schedule(grant, interval, skip, &cancellation) {
                Ok(s) => {
                    let v = self.time_schedule_value(result_kind, s)?;
                    self.tagged(out, 0, v)
                }
                Err(e) => self.timer_issue(out, e),
            };
        }
        let duration = if code == 360 {
            self.time_int(args[0], 0)?.to_u64()
        } else {
            None
        };
        let deadline = if code == 361 {
            Some(rava_host::Deadline {
                domain: self.time_unsigned(args[0], 0)?,
                instant: self.time_unsigned(args[0], 1)?,
            })
        } else {
            None
        };
        let schedule = if code == 363 {
            Some(Schedule {
                domain: self.time_unsigned(args[0], 0)?,
                next: self.time_unsigned(args[0], 1)?,
                interval: self.time_unsigned(args[0], 2)?,
                skip: self
                    .variant(
                        self.rf(args[0].0, args[0].1, 3)?,
                        self.field_kind(args[0].1, 3)?,
                    )?
                    .case
                    == 0,
            })
        } else {
            None
        };
        let suspension = self
            .task_context
            .as_ref()
            .map(rava_host::tasks::TaskContext::suspend);
        let result = match code {
            360 => self
                .host
                .timer_wait_for(grant, duration, &cancellation)
                .map(|()| None),
            361 => self
                .host
                .timer_wait_until(
                    grant,
                    deadline.ok_or(RuntimeError::InvalidKind)?,
                    &cancellation,
                )
                .map(|()| None),
            363 => self
                .host
                .next_tick(
                    grant,
                    schedule.ok_or(RuntimeError::InvalidKind)?,
                    &cancellation,
                )
                .map(Some),
            _ => return Err(RuntimeError::InvalidKind),
        };
        drop(suspension);
        let result = self.time_resumed(grant, &cancellation, result);
        match result {
            Err(Failure::Domain(e)) => self.timer_issue(out, e),
            Err(Failure::Guard(_)) => Err(RuntimeError::allocation("timer process guard", None)),
            Ok(None) => self.tagged(out, 0, 0),
            Ok(Some(t)) => {
                let sk = self.field_kind(result_kind, 0)?;
                let s = self.time_schedule_value(sk, t.schedule)?;
                let missed = self.natural(
                    self.field_kind(result_kind, 1)?,
                    usize::try_from(t.missed).map_err(|_| RuntimeError::InvalidKind)?,
                )?;
                let tick = self.build_record(result_kind, &[s, missed])?;
                self.tagged(out, 0, tick)
            }
        }
    }
    fn time_resumed(
        &self,
        grant: rava_host::Grant,
        cancellation: &rava_host::transport::Cancellation,
        result: Result<Option<rava_host::time::Tick>, Failure>,
    ) -> Result<Option<rava_host::time::Tick>, Failure> {
        match result {
            Err(Failure::Guard(e)) => Err(Failure::Guard(e)),
            Err(Failure::Domain(TimerIssue::Denied)) => Err(Failure::Domain(TimerIssue::Denied)),
            domain_result => {
                self.host.timer_read(grant, None)?;
                match domain_result {
                    Ok(value) => {
                        self.host.timer_ready(grant, cancellation)?;
                        Ok(value)
                    }
                    Err(error) => Err(error),
                }
            }
        }
    }
    fn time_schedule_value(&mut self, kind: u32, s: Schedule) -> Result<u64, RuntimeError> {
        let domain = self.allocate(BigInt::from(s.domain))?;
        let next = self.allocate(BigInt::from(s.next))?;
        let interval = self.allocate(BigInt::from(s.interval))?;
        let policy = self.tagged(self.field_kind(kind, 3)?, usize::from(!s.skip), 0)?;
        self.build_record(kind, &[domain, next, interval, policy])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standard_test_schema::Schemas;
    #[test]
    fn zone_decoder_admits_exact_envelope_before_backend_work() {
        let (_, data) = jiff_tzdb::get("America/New_York").unwrap();
        let envelope = data.len() * 32 + 65536;
        for enough in [false, true] {
            let mut r = Runtime::default();
            r.enter().unwrap();
            r.heap_budget = r.charged_bytes + envelope - usize::from(!enough);
            let steps = r.steps;
            let result = r.collection_transaction(|r| {
                assert!(r.time_zone("America/New_York")?.is_some());
                Ok(0)
            });
            assert_eq!(result.is_ok(), enough);
            if !enough {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("collection temporary bytes")
                );
                assert_eq!(r.steps, steps);
            }
            assert_eq!(r.collection_temporary, 0);
        }
    }
    fn fixture() -> (Runtime, Schemas) {
        let mut r = Runtime::default();
        let mut s = Schemas::new();
        s.add(&mut r, "Duration");
        s.add(&mut r, "Outcome<Duration,Rava.Time.TimeTextIssue>");
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        (r, s)
    }
    #[test]
    fn exact_duration_parse_bits_and_publication_failures_rollback() {
        for mode in 0..4 {
            let (mut r, s) = fixture();
            let input = r
                .allocate_string(
                    "999999999999999999999999999999999999999999999999999999999999999999 weeks"
                        .into(),
                )
                .unwrap();
            let live = r.live;
            let charged = r.charged_bytes;
            if mode == 0 {
                r.limits.bits = 32;
            }
            if mode == 1 {
                r.heap_budget = charged + 10;
            }
            if mode == 2 {
                r.limits.steps = Some(r.steps + 1);
            }
            if mode == 3 {
                r.limits.values = live;
            }
            let result = r.collection_transaction(|r| {
                r.time_parse_duration(input, s.ids["Outcome<Duration,Rava.Time.TimeTextIssue>"])
            });
            assert!(result.is_err());
            assert_eq!(
                (r.live, r.charged_bytes, r.collection_temporary),
                (live, charged, 0)
            );
        }
    }
    #[test]
    fn duration_rendering_obeys_string_and_scratch_bounds() {
        for enough in [false, true] {
            let (mut r, s) = fixture();
            let duration = r
                .wrapped_int(s.ids["Duration"], BigInt::from(1_000_000_000u64))
                .unwrap();
            r.budgets.string_bytes = 8 - usize::from(!enough);
            let result =
                r.collection_transaction(|r| r.time_render_duration((duration, s.ids["Duration"])));
            if enough {
                assert_eq!(r.get_string(result.unwrap()).unwrap(), "1 second");
            } else {
                assert!(result.unwrap_err().to_string().contains("String bytes"));
            }
            assert_eq!(r.collection_temporary, 0);
        }
    }
}
#[cfg(test)]
mod review_tests {
    use super::*;
    use crate::standard_test_schema::Schemas;
    #[test]
    fn renderer_admits_string_live_and_heap_before_emission_work() {
        for mode in 0..3 {
            let mut r = Runtime::default();
            r.enter().unwrap();
            let before = r.charged_bytes;
            if mode == 0 {
                r.budgets.string_bytes = 7;
            }
            if mode == 1 {
                r.limits.values = r.live;
            }
            if mode == 2 {
                r.heap_budget = before + 143;
            }
            r.limits.steps = Some(r.steps);
            let calls = std::cell::Cell::new(0);
            let error = r
                .collection_transaction(|r| {
                    r.time_render(|w| {
                        calls.set(calls.get() + 1);
                        w.write_str("1 second")
                    })
                })
                .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(["String bytes", "live managed values", "managed value bytes"][mode]),
                "{error}"
            );
            assert_eq!(calls.get(), 1);
            assert_eq!(r.charged_bytes, before);
        }
        let mut r = Runtime::default();
        r.enter().unwrap();
        r.budgets.string_bytes = 8;
        r.heap_budget = r.charged_bytes + 144;
        let h = r
            .collection_transaction(|r| r.time_render(|w| w.write_str("1 second")))
            .unwrap();
        assert_eq!(r.get_string(h).unwrap(), "1 second");
    }
    #[test]
    fn retained_zero_duration_strings_have_exact_charge_and_capacity() {
        let mut r = Runtime::default();
        let mut s = Schemas::new();
        let k = s.add(&mut r, "Duration");
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        let d = r.wrapped_int(k, BigInt::zero()).unwrap();
        let before = r.charged_bytes;
        for _ in 0..100 {
            let h = r
                .collection_transaction(|r| r.time_render_duration((d, k)))
                .unwrap();
            let ManagedValue::String(value) = r.slots[r.index(h).unwrap()].value.as_ref().unwrap()
            else {
                panic!()
            };
            assert_eq!((value.as_str(), value.capacity()), ("0 seconds", 9));
        }
        assert_eq!(r.charged_bytes - before, 100 * (128 + 18));
        assert_eq!(r.collection_temporary, 0);
    }
    #[test]
    fn duration_terms_reuse_scratch_for_a_large_accumulated_sum() {
        let mut r = Runtime::default();
        let mut s = Schemas::new();
        let k = s.add(&mut r, "Outcome<Duration,Rava.Time.TimeTextIssue>");
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        let n = BigInt::from(1u32) << 4095;
        let source = format!("{n} nanoseconds{}", " 0 nanoseconds".repeat(1000));
        let length = source.len();
        let h = r.allocate_string(source).unwrap();
        r.heap_budget = r.charged_bytes + length + 16384;
        let result = r
            .collection_transaction(|r| r.time_parse_duration(h, k))
            .unwrap();
        let duration = r.variant(result, k).unwrap().payload.unwrap();
        let dk = r.payload_kind(k, 0).unwrap();
        assert_eq!(r.time_int((duration, dk), 0).unwrap(), &n);
        assert_eq!(r.collection_temporary, 0);
    }
    #[test]
    fn parts_use_bounded_stack_storage_and_rollback_at_publication_limit() {
        for enough in [false, true] {
            let mut r = Runtime::default();
            let mut s = Schemas::new();
            let k = s.add(&mut r, "Rava.Time.CivilDate");
            let out = s.add(&mut r, "Rava.Time.DateParts");
            r.seal_schemas().unwrap();
            r.enter().unwrap();
            let d = r
                .wrapped_int(k, BigInt::from(text::ordinal(2000, 1, 1)))
                .unwrap();
            let live = r.live;
            let charge = r.charged_bytes;
            r.limits.values = live + 6 - usize::from(!enough);
            let result = r.collection(371, &[(d, k)], out);
            assert_eq!(result.is_ok(), enough);
            if !enough {
                assert_eq!((r.live, r.charged_bytes), (live, charge));
            }
        }
    }
    #[test]
    fn queued_resumption_rechecks_clock_even_after_typed_cancellation() {
        use rava_host::{
            Host, Persistence, Request,
            tasks::{self, Completion, Policy, TaskAuthority, TaskLimits},
            transport::Cancellation,
        };
        use std::sync::atomic::{AtomicBool, Ordering};
        for revoke in [false, true] {
            let mut host = Host::memory();
            host.set_monotonic(Some(0)).unwrap();
            let g = host
                .grant(Request {
                    name: "clock".into(),
                    kind: Kind::Clock,
                    root: None,
                    maximum: 1,
                    persistence: Persistence::Accepted,
                    provider: None,
                    file_policy: None,
                })
                .unwrap();
            let worker = host.fork_task().unwrap();
            let authority = TaskAuthority::new(1).unwrap();
            let suspended = AtomicBool::new(false);
            let occupied = AtomicBool::new(false);
            let returned = AtomicBool::new(false);
            std::thread::scope(|scope| {
                let first = scope.spawn(|| {
                    tasks::run(
                        authority.clone(),
                        1,
                        1,
                        Policy::CollectAll,
                        TaskLimits::default(),
                        None,
                        |_, ctx| {
                            let mut r = Runtime::default();
                            r.host = worker.fork_task().unwrap();
                            let cancel = Cancellation::default();
                            cancel.cancel();
                            let lease = ctx.suspend();
                            suspended.store(true, Ordering::Release);
                            while !occupied.load(Ordering::Acquire) {
                                std::thread::yield_now();
                            }
                            let result = r.host.timer_wait_for(g, Some(0), &cancel).map(|()| None);
                            assert_eq!(result, Err(Failure::Domain(TimerIssue::Cancelled)));
                            returned.store(true, Ordering::Release);
                            drop(lease);
                            assert_eq!(
                                r.time_resumed(g, &cancel, result),
                                Err(Failure::Domain(if revoke {
                                    TimerIssue::Denied
                                } else {
                                    TimerIssue::Unavailable
                                }))
                            );
                            Completion::Settled {
                                value: (),
                                imperfect: false,
                            }
                        },
                    )
                });
                while !suspended.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
                let controlling = std::sync::Mutex::new(host.fork_task().unwrap());
                let second = tasks::run(
                    authority.clone(),
                    1,
                    1,
                    Policy::CollectAll,
                    TaskLimits::default(),
                    None,
                    |_, _| {
                        occupied.store(true, Ordering::Release);
                        while !returned.load(Ordering::Acquire) {
                            std::thread::yield_now();
                        }
                        let mut h = controlling.lock().unwrap();
                        if revoke {
                            h.revoke(g).unwrap();
                        } else {
                            h.set_monotonic(None).unwrap();
                        }
                        Completion::Settled {
                            value: (),
                            imperfect: false,
                        }
                    },
                );
                assert_eq!(second.stop, tasks::Stop::Completed);
                assert_eq!(first.join().unwrap().stop, tasks::Stop::Completed);
            });
        }
    }
}

#[cfg(test)]
mod precedence_tests {
    use super::*;
    #[test]
    fn foreign_deadline_denial_precedes_unavailable_clock_after_resume() {
        let mut r = Runtime::default();
        r.host = rava_host::Host::memory();
        let grant = r
            .host
            .grant(rava_host::Request {
                name: "clock".into(),
                kind: Kind::Clock,
                root: None,
                maximum: 1,
                persistence: rava_host::Persistence::Accepted,
                provider: None,
                file_policy: None,
            })
            .unwrap();
        let cancellation = rava_host::transport::Cancellation::default();
        let deadline = rava_host::Deadline {
            domain: r.host.clock_domain() + 1,
            instant: 0,
        };
        let result = r
            .host
            .timer_wait_until(grant, deadline, &cancellation)
            .map(|()| None);
        assert_eq!(result, Err(Failure::Domain(TimerIssue::Denied)));
        assert_eq!(
            r.time_resumed(grant, &cancellation, result),
            Err(Failure::Domain(TimerIssue::Denied))
        );
    }
}
