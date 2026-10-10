//! Public Pattern kernels, immutable compiled attachments and typed results.
use super::pattern_engine::{self as engine, Issue, NONE, Part, Program, Replacement, Work};
use super::*;
use num_traits::ToPrimitive;
use std::{mem::size_of, ops::Range, sync::Arc};

struct Hit {
    slots: Vec<usize>,
}
impl Hit {
    fn range(&self) -> Range<usize> {
        self.slots[0]..self.slots[1]
    }
}
impl Runtime {
    fn pattern_read<T>(
        &mut self,
        input: u64,
        second: Option<u64>,
        f: impl FnOnce(&str, Option<&str>, &mut Work<'_, '_>) -> Result<T, RuntimeError>,
    ) -> Result<T, RuntimeError> {
        let mut used = self.pattern_work.unwrap_or(0);
        let maximum = self.budgets.pattern_work;
        let result = self.string_read(input, second, |a, b, memory| {
            f(
                a,
                b,
                &mut Work {
                    memory,
                    used: &mut used,
                    maximum,
                },
            )
        });
        self.pattern_work = Some(used);
        result
    }
    fn pattern_charge(&mut self, n: usize) -> Result<(), RuntimeError> {
        let used = self.pattern_work.unwrap_or(0);
        let next = used.checked_add(n).ok_or_else(|| {
            RuntimeError::budget("Pattern work", self.budgets.pattern_work as u64, None)
        })?;
        if next > self.budgets.pattern_work {
            return Err(RuntimeError::budget(
                "Pattern work",
                self.budgets.pattern_work as u64,
                Some(next as u64),
            ));
        }
        self.codec_work(n)?;
        self.pattern_work = Some(next);
        Ok(())
    }
    fn pattern_program(&self, handle: u64) -> Result<Arc<Program>, RuntimeError> {
        if self.role(self.actual_kind(handle)?) != rava_core::patterns::PATTERN_ROLE {
            return Err(RuntimeError::InvalidKind);
        }
        self.pattern_programs
            .get(&handle)
            .cloned()
            .ok_or(RuntimeError::InvalidHandle)
    }
    fn pattern_replacement(&self, handle: u64) -> Result<Arc<Replacement>, RuntimeError> {
        if self.role(self.actual_kind(handle)?) != rava_core::patterns::REPLACEMENT_ROLE {
            return Err(RuntimeError::InvalidKind);
        }
        self.pattern_replacements
            .get(&handle)
            .cloned()
            .ok_or(RuntimeError::InvalidHandle)
    }
    fn pattern_range(&mut self, kind: u32, range: Range<usize>) -> Result<u64, RuntimeError> {
        let a = self.string_new_index(self.field_kind(kind, 0)?, range.start)?;
        let b = self.string_new_index(self.field_kind(kind, 1)?, range.end)?;
        self.build_record(kind, &[a, b])
    }
    fn pattern_source_range(
        &mut self,
        source: u64,
        kind: u32,
        bytes: Range<usize>,
    ) -> Result<u64, RuntimeError> {
        let range = self.pattern_read(source, None, |s, _, work| {
            let before = s.get(..bytes.start).ok_or(RuntimeError::InvalidKind)?;
            let within = s.get(bytes.clone()).ok_or(RuntimeError::InvalidKind)?;
            work.ticks(bytes.end)?;
            let a = before.chars().count();
            Ok(a..a + within.chars().count())
        })?;
        self.pattern_range(kind, range)
    }
    fn pattern_issue(&mut self, source: u64, out: u32, issue: Issue) -> Result<u64, RuntimeError> {
        let reason = self.payload_kind(out, 1)?;
        let unsupported = matches!(issue, Issue::Unsupported { .. });
        let (case, payload) = match issue {
            Issue::Unsupported { construct, range }
            | Issue::Malformed {
                part: construct,
                range,
            } => {
                let case = if unsupported { 0 } else { 1 };
                let kind = self.payload_kind(reason, case)?;
                let construct = self.tagged(self.field_kind(kind, 0)?, construct, 0)?;
                let range = self.pattern_source_range(source, self.field_kind(kind, 1)?, range)?;
                (case, self.build_record(kind, &[construct, range])?)
            }
            Issue::TooDeep { at } | Issue::TooManyGroups { at } => {
                let (case, maximum) = if matches!(issue, Issue::TooDeep { .. }) {
                    (2, 64)
                } else {
                    (3, 32)
                };
                let kind = self.payload_kind(reason, case)?;
                let maximum = self.natural(self.field_kind(kind, 0)?, maximum)?;
                let at = self.pattern_read(source, None, |s, _, work| {
                    work.ticks(at)?;
                    Ok(s.get(..at)
                        .ok_or(RuntimeError::InvalidKind)?
                        .chars()
                        .count())
                })?;
                let at = self.string_new_index(self.field_kind(kind, 1)?, at)?;
                (case, self.build_record(kind, &[maximum, at])?)
            }
            Issue::TooLong { requested } => {
                let kind = self.payload_kind(reason, 4)?;
                let requested = self.natural(self.field_kind(kind, 0)?, requested)?;
                let maximum = self.natural(self.field_kind(kind, 1)?, 65_536)?;
                (4, self.build_record(kind, &[requested, maximum])?)
            }
            Issue::TooLarge { bound } => {
                let kind = self.payload_kind(reason, 5)?;
                let maximum =
                    self.natural(self.field_kind(kind, 1)?, [1_048_576, 262_144, 512][bound])?;
                let bound = self.tagged(self.field_kind(kind, 0)?, bound, 0)?;
                (5, self.build_record(kind, &[bound, maximum])?)
            }
        };
        let reason = self.tagged(reason, case, payload)?;
        self.tagged(out, 1, reason)
    }
    fn pattern_temporary(&mut self, items: usize, width: usize) -> Result<(), RuntimeError> {
        self.temporary(items, width).map_err(|error| match error {
            RuntimeError::Limit(mut limit) => {
                limit.resource = "String scratch bytes";
                RuntimeError::Limit(limit)
            }
            other => other,
        })
    }
    fn pattern_vector<T>(&mut self, length: usize) -> Result<Vec<T>, RuntimeError> {
        self.pattern_temporary(length, size_of::<T>())?;
        let mut vector = Vec::new();
        vector.try_reserve_exact(length).map_err(|_| {
            RuntimeError::allocation(
                "String scratch bytes",
                Some((length * size_of::<T>()) as u64),
            )
        })?;
        Ok(vector)
    }
    fn pattern_pieces(&mut self, mut value: u64, kind: u32) -> Result<Vec<u64>, RuntimeError> {
        let (link_kind, element) = self.list_shape(kind)?;
        let mut values = Vec::new();
        loop {
            self.tick()?;
            let node = self.variant(value, kind)?;
            if node.case == 0 {
                return Ok(values);
            }
            if values.len() >= self.budgets.collection_entries {
                return Err(RuntimeError::budget(
                    "collection entries",
                    self.budgets.collection_entries as u64,
                    values.len().checked_add(1).map(|n| n as u64),
                ));
            }
            let link = node.payload.ok_or(RuntimeError::InvalidKind)?;
            let head = self.project_record(link, link_kind, 0, element)?;
            value = self.project_record(link, link_kind, 1, kind)?;
            self.pattern_push(&mut values, head)?;
        }
    }
    fn pattern_push<T>(&mut self, values: &mut Vec<T>, value: T) -> Result<(), RuntimeError> {
        if values.len() == values.capacity() {
            let old = values.capacity();
            let capacity = old.saturating_mul(2).max(8);
            self.pattern_temporary(capacity, size_of::<T>())?;
            values.try_reserve_exact(capacity - old).map_err(|_| {
                RuntimeError::allocation(
                    "String scratch bytes",
                    Some((capacity * size_of::<T>()) as u64),
                )
            })?;
            self.collection_temporary -= old * size_of::<T>();
        }
        values.push(value);
        Ok(())
    }
    fn pattern_searcher<'a>(
        &mut self,
        input: u64,
        program: &'a Program,
    ) -> Result<engine::Searcher<'a>, RuntimeError> {
        let search = self.pattern_read(input, None, |_, _, work| program.searcher(work))?;
        self.pattern_temporary(program.search_scratch(), 1)?;
        Ok(search)
    }
    fn pattern_next_hit(
        &mut self,
        input: u64,
        program: &Program,
        search: &mut engine::Searcher<'_>,
        start: usize,
        captures: bool,
    ) -> Result<Option<Hit>, RuntimeError> {
        self.task_checkpoint()?;
        let hit = self.pattern_read(input, None, |s, _, work| {
            if search.find(s, start, captures, work)?.is_none() {
                return Ok(None);
            }
            let count = if captures { program.groups() * 2 } else { 2 };
            let mut slots = work.memory.vector(count)?;
            slots.resize(count, NONE);
            let captured = search.slots().len().min(count);
            slots[..captured].copy_from_slice(&search.slots()[..captured]);
            Ok(Some(Hit { slots }))
        })?;
        if let Some(hit) = &hit {
            self.pattern_temporary(hit.slots.capacity(), size_of::<usize>())?;
        }
        Ok(hit)
    }
    fn pattern_hits(
        &mut self,
        input: u64,
        program: &Program,
        start: usize,
        captures: bool,
        first: bool,
    ) -> Result<Vec<Hit>, RuntimeError> {
        let mut search = self.pattern_searcher(input, program)?;
        let mut hits = Vec::new();
        let mut at = start;
        while let Some(hit) = self.pattern_next_hit(input, program, &mut search, at, captures)? {
            let next = engine::next(self.get_string(input)?, &hit.range());
            self.pattern_push(&mut hits, hit)?;
            if first {
                break;
            }
            let Some(next) = next else {
                break;
            };
            at = next;
        }
        drop(search);
        self.collection_temporary -= program.search_scratch();
        Ok(hits)
    }
    fn pattern_collect(
        &mut self,
        input: u64,
        program: &Program,
        out: u32,
        split: bool,
    ) -> Result<u64, RuntimeError> {
        let mut search = self.pattern_searcher(input, program)?;
        let mut at = 0;
        let mut previous = 0;
        let mut cursor = (0, 0);
        let mut values = Vec::new();
        let element = self.list_shape(out)?.1;
        while let Some(hit) = self.pattern_next_hit(input, program, &mut search, at, !split)? {
            let range = hit.range();
            let next = engine::next(self.get_string(input)?, &range);
            let value = if split {
                self.pattern_charge(range.start - previous)?;
                self.string_copy(input, previous..range.start)?
            } else {
                self.pattern_match(input, program, &hit, element, &mut cursor)?
            };
            let scratch = hit.slots.capacity() * size_of::<usize>();
            drop(hit);
            self.collection_temporary -= scratch;
            self.pattern_push(&mut values, value)?;
            previous = range.end;
            let Some(next) = next else {
                break;
            };
            at = next;
        }
        drop(search);
        self.collection_temporary -= program.search_scratch();
        if split {
            let end = self.get_string(input)?.len();
            self.pattern_charge(end - previous)?;
            let tail = self.string_copy(input, previous..end)?;
            self.pattern_push(&mut values, tail)?;
        }
        self.build_list(out, &values)
    }
    fn pattern_match(
        &mut self,
        input: u64,
        program: &Program,
        hit: &Hit,
        out: u32,
        cursor: &mut (usize, usize),
    ) -> Result<u64, RuntimeError> {
        let slots = self.pattern_read(input, None, |s, _, work| {
            let mut endpoints = [NONE; 66];
            let count = hit.slots.len();
            endpoints[..count].copy_from_slice(&hit.slots);
            endpoints[..count].sort_unstable();
            let mut positions = [NONE; 66];
            for i in 0..count {
                let point = endpoints[i];
                if point == NONE {
                    break;
                }
                if point < cursor.0 {
                    return Err(RuntimeError::InvalidKind);
                }
                work.ticks(point - cursor.0)?;
                cursor.1 += s
                    .get(cursor.0..point)
                    .ok_or(RuntimeError::InvalidKind)?
                    .chars()
                    .count();
                cursor.0 = point;
                positions[i] = cursor.1;
            }
            let mut result = [NONE; 66];
            for (i, point) in hit.slots.iter().enumerate() {
                if *point != NONE {
                    let position = endpoints[..count]
                        .binary_search(point)
                        .map_err(|_| RuntimeError::InvalidKind)?;
                    result[i] = positions[position];
                }
            }
            Ok(result)
        })?;
        let groups = self.field_kind(out, 2)?;
        let option = self.list_shape(groups)?.1;
        let capture = self.payload_kind(option, 0)?;
        let mut handles = self.pattern_vector(program.groups())?;
        let mut whole = None;
        for (index, pair) in hit.slots.chunks_exact(2).enumerate() {
            let value = if pair[0] == NONE {
                self.tagged(option, 1, 0)?
            } else {
                let range = self.pattern_range(
                    self.field_kind(capture, 0)?,
                    slots[index * 2]..slots[index * 2 + 1],
                )?;
                self.pattern_charge(pair[1] - pair[0])?;
                let text = self.string_copy(input, pair[0]..pair[1])?;
                if index == 0 {
                    whole = Some((range, text));
                }
                let value = self.build_record(capture, &[range, text])?;
                self.tagged(option, 0, value)?
            };
            handles.push(value);
        }
        let list = self.build_list(groups, &handles)?;
        let dictionary = self.field_kind(out, 3)?;
        let entries = self.field_kind(dictionary, 0)?;
        let pair = self.list_shape(entries)?.1;
        let mut named = self.pattern_vector(program.groups())?;
        for (i, name) in program.names.iter().enumerate() {
            if let Some(name) = name {
                self.pattern_charge(name.len())?;
                self.revised_charge(0, 128 + 2 * name.len())?;
                let key = self.allocate_string(name.clone())?;
                named.push(self.build_record(pair, &[key, handles[i]])?);
            }
        }
        let entries = self.build_list(entries, &named)?;
        let dictionary = self.build_record(dictionary, &[entries])?;
        let temporary = (handles.capacity() + named.capacity()) * size_of::<u64>();
        drop(handles);
        drop(named);
        self.collection_temporary -= temporary;
        let (range, text) = whole.ok_or(RuntimeError::InvalidKind)?;
        self.build_record(out, &[range, text, list, dictionary])
    }
    fn pattern_rewrite(
        &mut self,
        input: u64,
        hits: &[Hit],
        template: Option<(u64, &Replacement)>,
        pieces: Option<&[u64]>,
    ) -> Result<u64, RuntimeError> {
        let input_length = self.get_string(input)?.len();
        let mut length = input_length;
        for (index, hit) in hits.iter().enumerate() {
            let bytes = hit.range();
            let addition = if let Some((template, replacement)) = template {
                let mut length = 0usize;
                for part in &replacement.parts {
                    self.pattern_charge(1)?;
                    let n = match part {
                        Part::Literal(r) => r.len(),
                        Part::Group(g) => {
                            let a = hit.slots[g * 2];
                            let b = hit.slots[g * 2 + 1];
                            if a == NONE { 0 } else { b - a }
                        }
                    };
                    length = length.checked_add(n).ok_or_else(|| {
                        RuntimeError::budget("String bytes", self.budgets.string_bytes as u64, None)
                    })?;
                }
                self.get_string(template)?;
                length
            } else if let Some(value) = pieces.and_then(|v| v.get(index)) {
                self.get_string(*value)?.len()
            } else {
                bytes.len()
            };
            length = length
                .checked_sub(bytes.len())
                .and_then(|n| n.checked_add(addition))
                .ok_or_else(|| {
                    RuntimeError::budget("String bytes", self.budgets.string_bytes as u64, None)
                })?;
        }
        if length > self.budgets.string_bytes {
            return Err(RuntimeError::budget(
                "String bytes",
                self.budgets.string_bytes as u64,
                Some(length as u64),
            ));
        }
        self.revised_charge(0, 128usize.saturating_add(2usize.saturating_mul(length)))?;
        let mut result = String::new();
        result
            .try_reserve_exact(length)
            .map_err(|_| RuntimeError::allocation("String bytes", Some(length as u64)))?;
        let mut position = 0;
        for (index, hit) in hits.iter().enumerate() {
            let range = hit.range();
            self.pattern_charge(range.start - position)?;
            result.push_str(&self.get_string(input)?[position..range.start]);
            if let Some((template, replacement)) = template {
                for part in &replacement.parts {
                    self.pattern_charge(1)?;
                    match part {
                        Part::Literal(r) => {
                            self.pattern_charge(r.len())?;
                            result.push_str(&self.get_string(template)?[r.clone()]);
                        }
                        Part::Group(g) => {
                            let a = hit.slots[g * 2];
                            let b = hit.slots[g * 2 + 1];
                            if a != NONE {
                                self.pattern_charge(b - a)?;
                                result.push_str(&self.get_string(input)?[a..b]);
                            }
                        }
                    }
                }
            } else if let Some(value) = pieces.and_then(|v| v.get(index)) {
                self.pattern_charge(self.get_string(*value)?.len())?;
                result.push_str(self.get_string(*value)?);
            } else {
                self.pattern_charge(range.len())?;
                result.push_str(&self.get_string(input)?[range.clone()]);
            }
            position = range.end;
        }
        self.pattern_charge(input_length - position)?;
        result.push_str(&self.get_string(input)?[position..]);
        self.allocate_string(result)
    }
    pub(super) fn pattern_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::patterns::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        self.pattern_work = Some(0);
        self.numeric_poll()?;
        match code {
            287 => {
                let source = args[0].0;
                match self.pattern_read(source, None, |s, _, work| engine::compile(s, work))? {
                    Err(issue) => self.pattern_issue(source, out, issue),
                    Ok(program) => {
                        let charge = program.charge;
                        self.pattern_temporary(charge, 1)?;
                        let program = Arc::new(program);
                        let kind = self.payload_kind(out, 0)?;
                        let handle = self.build_record(kind, &[source])?;
                        self.collection_temporary -= charge;
                        self.charged_bytes += charge;
                        self.pattern_programs.insert(handle, program);
                        self.tagged(out, 0, handle)
                    }
                }
            }
            288 => {
                self.pattern_program(args[0].0)?;
                let source = self.rf(args[0].0, args[0].1, 0)?;
                let len = self.get_string(source)?.len();
                self.pattern_charge(len)?;
                self.string_copy(source, 0..len)
            }
            289 => {
                let program = self.pattern_program(args[0].0)?;
                let option = self.list_shape(out)?.1;
                let mut items = self.pattern_vector(program.groups())?;
                for name in &program.names {
                    items.push(if let Some(name) = name {
                        self.pattern_charge(name.len())?;
                        self.revised_charge(0, 128 + 2 * name.len())?;
                        let s = self.allocate_string(name.clone())?;
                        self.tagged(option, 0, s)?
                    } else {
                        self.tagged(option, 1, 0)?
                    });
                }
                self.build_list(out, &items)
            }
            290 => {
                let program = self.pattern_program(args[1].0)?;
                self.task_checkpoint()?;
                Ok(u64::from(self.pattern_read(
                    args[0].0,
                    None,
                    |s, _, w| program.searcher(w)?.has(s, w),
                )?))
            }
            291 => {
                let program = self.pattern_program(args[1].0)?;
                let start = self.string_index(args[2].0, args[2].1)?.to_usize();
                let (byte, length) = self.pattern_read(args[0].0, None, |s, _, w| {
                    let mut length = 0;
                    for (byte, c) in s.char_indices() {
                        if Some(length) == start {
                            return Ok((Some(byte), length));
                        }
                        w.ticks(c.len_utf8())?;
                        length += 1;
                    }
                    Ok((
                        if Some(length) == start {
                            Some(s.len())
                        } else {
                            None
                        },
                        length,
                    ))
                })?;
                let Some(byte) = byte else {
                    let issue = self.payload_kind(out, 1)?;
                    let detail = self.payload_kind(issue, 0)?;
                    let length = self.natural(self.field_kind(detail, 1)?, length)?;
                    let value = self.build_record(detail, &[args[2].0, length])?;
                    let reason = self.tagged(issue, 0, value)?;
                    return self.tagged(out, 1, reason);
                };
                let hits = self.pattern_hits(args[0].0, &program, byte, true, true)?;
                let option = self.payload_kind(out, 0)?;
                let option = if let Some(hit) = hits.first() {
                    let m = self.pattern_match(
                        args[0].0,
                        &program,
                        hit,
                        self.payload_kind(option, 0)?,
                        &mut (byte, length),
                    )?;
                    self.tagged(option, 0, m)?
                } else {
                    self.tagged(option, 1, 0)?
                };
                self.tagged(out, 0, option)
            }
            292 | 293 => {
                let program = self.pattern_program(args[1].0)?;
                self.pattern_collect(args[0].0, &program, out, code == 293)
            }
            294 => {
                let program = self.pattern_program(args[0].0)?;
                match self.pattern_read(args[1].0, None, |s, _, w| {
                    Replacement::compile(s, &program, w)
                })? {
                    Err(issue) => {
                        let reason = self.payload_kind(out, 1)?;
                        let case = 3 - issue.case;
                        let range = self.pattern_source_range(
                            args[1].0,
                            self.payload_kind(reason, case)?,
                            issue.range,
                        )?;
                        let reason = self.tagged(reason, case, range)?;
                        self.tagged(out, 1, reason)
                    }
                    Ok(replacement) => {
                        let charge = replacement.charge;
                        self.pattern_temporary(charge, 1)?;
                        let replacement = Arc::new(replacement);
                        let kind = self.payload_kind(out, 0)?;
                        let handle = self.build_record(kind, &[args[0].0, args[1].0])?;
                        self.collection_temporary -= charge;
                        self.charged_bytes += charge;
                        self.pattern_replacements.insert(handle, replacement);
                        self.tagged(out, 0, handle)
                    }
                }
            }
            295 => {
                self.pattern_replacement(args[0].0)?;
                let pattern = self.rf(args[0].0, args[0].1, 0)?;
                self.pattern_program(pattern)?;
                Ok(pattern)
            }
            296 => {
                self.pattern_replacement(args[0].0)?;
                let template = self.rf(args[0].0, args[0].1, 1)?;
                let len = self.get_string(template)?.len();
                self.pattern_charge(len)?;
                self.string_copy(template, 0..len)
            }
            297 | 298 => {
                let replacement = self.pattern_replacement(args[1].0)?;
                let pattern = self.rf(args[1].0, args[1].1, 0)?;
                let program = self.pattern_program(pattern)?;
                let template = self.rf(args[1].0, args[1].1, 1)?;
                let hits =
                    self.pattern_hits(args[0].0, &program, 0, replacement.captures, code == 298)?;
                self.pattern_rewrite(args[0].0, &hits, Some((template, &replacement)), None)
            }
            299 => {
                let program = self.pattern_program(args[1].0)?;
                let hits = self.pattern_hits(args[0].0, &program, 0, false, false)?;
                let pieces = self.pattern_pieces(args[2].0, args[2].1)?;
                self.pattern_rewrite(args[0].0, &hits, None, Some(&pieces))
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind};
    const P: u32 = RECORD_KIND_BASE;
    const R: u32 = RECORD_KIND_BASE + 1;
    fn fixture() -> (Runtime, u64, u64) {
        let mut r = Runtime::default();
        for (kind, public, kernel, role, fields) in [
            (P, "Pattern", "KernelPattern", 51, vec![("source", 4)]),
            (
                R,
                "Replacement",
                "KernelReplacement",
                52,
                vec![("pattern", P), ("template", 4)],
            ),
        ] {
            r.schema_begin(kind, fields.len()).unwrap();
            for c in kernel.chars() {
                r.schema_name(kind, None, c as u32).unwrap();
            }
            r.type_role(kind, role).unwrap();
            for c in public.chars() {
                r.type_label(kind, c as u32).unwrap();
            }
            r.type_nominal(
                kind,
                rava_core::NominalIdentity {
                    declaration: SymbolKey {
                        module: ModuleIdentity::Standard {
                            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                            domain: "Rava.Pattern".into(),
                        },
                        kind: SymbolKind::Builtin,
                        name: vec![kernel.into()],
                    },
                    arguments: vec![],
                    public: false,
                },
            )
            .unwrap();
            for (i, (name, ty)) in fields.iter().enumerate() {
                r.schema_field(kind, i, *ty).unwrap();
                for c in name.chars() {
                    r.schema_name(kind, Some(i), c as u32).unwrap();
                }
            }
        }
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        let source = r.allocate_string("(?<letter>é)".into()).unwrap();
        let program = r
            .pattern_read(source, None, |s, _, w| engine::compile(s, w))
            .unwrap()
            .unwrap();
        let handle = r.build_record(P, &[source]).unwrap();
        r.charged_bytes += program.charge;
        r.pattern_programs.insert(handle, Arc::new(program));
        let template = r.allocate_string("${letter}:${0}".into()).unwrap();
        let program = r.pattern_program(handle).unwrap();
        let replacement = r
            .pattern_read(template, None, |s, _, w| {
                Replacement::compile(s, &program, w)
            })
            .unwrap()
            .unwrap();
        let rewrite = r.build_record(R, &[handle, template]).unwrap();
        r.charged_bytes += replacement.charge;
        r.pattern_replacements
            .insert(rewrite, Arc::new(replacement));
        (r, handle, rewrite)
    }
    #[test]
    fn pattern_snapshots_share_immutable_programs_and_charge_each_runtime() {
        let (mut parent, pattern, rewrite) = fixture();
        let original = parent.pattern_program(pattern).unwrap();
        let original_rewrite = parent.pattern_replacement(rewrite).unwrap();
        let wire = parent.snapshot(&[(rewrite, R)], usize::MAX).unwrap();
        assert!(wire.charge > original.charge + original_rewrite.charge);
        assert!(matches!(
            parent.snapshot(&[(rewrite, R)], wire.charge - 1),
            Err(RuntimeError::Limit(_))
        ));
        parent.snapshot(&[(rewrite, R)], wire.charge).unwrap();
        let mut child = Runtime::default();
        child.install_task_schemas(&parent.task_schemas());
        child.enter().unwrap();
        let copied = child.import_snapshot(&wire, rewrite, R).unwrap();
        let copied_pattern = child.rf(copied, R, 0).unwrap();
        assert!(Arc::ptr_eq(
            &original,
            &child.pattern_program(copied_pattern).unwrap()
        ));
        assert!(Arc::ptr_eq(
            &original_rewrite,
            &child.pattern_replacement(copied).unwrap()
        ));
        assert_eq!(parent.charged_bytes, child.charged_bytes);
        parent.renew(0, 2).unwrap();
        assert!(parent.pattern_programs.is_empty());
        assert!(parent.pattern_replacements.is_empty());
        assert_eq!(parent.charged_bytes, 0);
        let source = child.collection(288, &[(copied_pattern, P)], 4).unwrap();
        assert_eq!(child.get_string(source).unwrap(), "(?<letter>é)");
        child.renew(0, 2).unwrap();
        assert!(child.pattern_programs.is_empty());
        assert!(child.pattern_replacements.is_empty());
        assert_eq!(child.charged_bytes, 0);
    }
    #[test]
    fn interrupted_snapshot_import_and_publication_restore_all_attachment_charges() {
        let (mut parent, pattern, rewrite) = fixture();
        let wire = parent.snapshot(&[(rewrite, R)], usize::MAX).unwrap();
        for headroom in [128, 256, parent.charged_bytes - 1] {
            let mut child = Runtime::default();
            child.install_task_schemas(&parent.task_schemas());
            child.enter().unwrap();
            child.heap_budget = headroom;
            assert!(
                child
                    .collection_transaction(|r| r.import_snapshot(&wire, rewrite, R))
                    .is_err()
            );
            assert_eq!(child.live, 0);
            assert_eq!(child.charged_bytes, 0);
            assert!(child.pattern_programs.is_empty());
            assert!(child.pattern_replacements.is_empty());
            assert_eq!(child.collection_temporary, 0);
        }
        let live = parent.live;
        let bytes = parent.charged_bytes;
        parent.limits.values = live;
        assert!(parent.collection(288, &[(pattern, P)], 4).is_err());
        assert_eq!(parent.live, live);
        assert_eq!(parent.charged_bytes, bytes);
        assert_eq!(parent.collection_temporary, 0);
        assert_eq!(parent.pattern_programs.len(), 1);
        assert_eq!(parent.pattern_replacements.len(), 1);
    }
    use crate::standard_test_schema::Schemas;
    fn kernel_fixture() -> (Runtime, Schemas, u32, u32, u32) {
        let mut r = Runtime::default();
        let mut types = Schemas::new();
        let compiled = types.add(
            &mut r,
            "Outcome<Rava.Pattern.Pattern,Rava.Pattern.PatternIssue>",
        );
        let replacement = types.add(
            &mut r,
            "Outcome<Rava.Pattern.Replacement,Rava.Pattern.ReplacementIssue>",
        );
        let found = types.add(&mut r, "Rava.Pattern.Match");
        types.add(&mut r, "List<String>");
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        (r, types, compiled, replacement, found)
    }
    #[test]
    fn outcome_failure_rolls_back_new_pattern_and_replacement_attachments() {
        let (mut r, types, compiled, replacement, _) = kernel_fixture();
        let source = r.allocate_string("(?<letter>é)".into()).unwrap();
        let template = r.allocate_string("${letter}:${0}".into()).unwrap();
        for code in [287, 294] {
            let (args, out) = if code == 287 {
                (vec![(source, 4)], compiled)
            } else {
                r.limits.values = 1_000_000;
                let ok = r.collection(287, &[(source, 4)], compiled).unwrap();
                let p = r
                    .variant_payload(ok, compiled, 0, types.ids["Rava.Pattern.Pattern"])
                    .unwrap();
                (
                    vec![(p, types.ids["Rava.Pattern.Pattern"]), (template, 4)],
                    replacement,
                )
            };
            let live = r.live;
            let charge = r.charged_bytes;
            let patterns = r.pattern_programs.len();
            let rewrites = r.pattern_replacements.len();
            r.limits.values = live + 1;
            assert_eq!(
                r.collection(code, &args, out).unwrap_err(),
                RuntimeError::budget(
                    "live managed values",
                    (live + 1) as u64,
                    Some((live + 2) as u64)
                ),
                "{code}"
            );
            assert_eq!(r.live, live);
            assert_eq!(r.charged_bytes, charge);
            assert_eq!(r.collection_temporary, 0);
            assert_eq!(r.pattern_programs.len(), patterns);
            assert_eq!(r.pattern_replacements.len(), rewrites);
            assert_eq!(r.get_string(source).unwrap(), "(?<letter>é)");
            assert_eq!(r.get_string(template).unwrap(), "${letter}:${0}");
        }
    }
    #[test]
    fn successful_matches_release_handle_scratch_and_growth_refuses_before_reallocation() {
        let (mut r, types, compiled, _, found) = kernel_fixture();
        let source = r.allocate_string("(?<letter>é)".into()).unwrap();
        let input = r.allocate_string("é".into()).unwrap();
        let ok = r.collection(287, &[(source, 4)], compiled).unwrap();
        let handle = r
            .variant_payload(ok, compiled, 0, types.ids["Rava.Pattern.Pattern"])
            .unwrap();
        let p = r.pattern_program(handle).unwrap();
        r.pattern_temporary(37, 1).unwrap();
        let initial = r.collection_temporary;
        for _ in 0..20 {
            r.pattern_match(
                input,
                &p,
                &Hit {
                    slots: vec![0, 2, 0, 2],
                },
                found,
                &mut (0, 0),
            )
            .unwrap();
            assert_eq!(r.collection_temporary, initial);
        }
        r.collection_temporary = 0;
        let live = r.live;
        let charge = r.charged_bytes;
        r.heap_budget = charge + 24 * size_of::<u64>() - 1;
        let error = r
            .collection_transaction(|r| {
                let mut values = Vec::new();
                for i in 0..9 {
                    r.pattern_push(&mut values, i as u64)?;
                }
                Ok(0)
            })
            .unwrap_err();
        assert_eq!(
            error,
            RuntimeError::budget(
                "String scratch bytes",
                r.heap_budget as u64,
                Some((charge + 24 * size_of::<u64>()) as u64)
            )
        );
        assert_eq!(r.live, live);
        assert_eq!(r.charged_bytes, charge);
        assert_eq!(r.collection_temporary, 0);
        assert_eq!(r.get_string(input).unwrap(), "é");
    }

    #[test]
    fn splice_uses_admitted_pieces_and_preserves_total_length_rules() {
        let (mut r, types, compiled, _, _) = kernel_fixture();
        let source = r.allocate_string("a".into()).unwrap();
        let input = r.allocate_string("a".repeat(9)).unwrap();
        let piece = r.allocate_string("x".into()).unwrap();
        let compiled_value = r.collection(287, &[(source, 4)], compiled).unwrap();
        let pk = types.ids["Rava.Pattern.Pattern"];
        let pattern = r.variant_payload(compiled_value, compiled, 0, pk).unwrap();
        let lk = types.ids["List<String>"];
        for n in [8, 9, 10] {
            let list = r.build_list(lk, &vec![piece; n]).unwrap();
            let args = [(input, 4), (pattern, pk), (list, lk)];
            let output = r.collection(299, &args, 4).unwrap();
            assert_eq!(
                r.get_string(output).unwrap(),
                if n == 8 { "xxxxxxxxa" } else { "xxxxxxxxx" }
            );
            let live = r.live;
            let charge = r.charged_bytes;
            r.heap_budget = charge;
            assert!(matches!(
                r.collection(299, &args, 4),
                Err(RuntimeError::Limit(ResourceLimit {
                    resource: "String scratch bytes",
                    ..
                }))
            ));
            assert_eq!(r.live, live);
            assert_eq!(r.charged_bytes, charge);
            assert_eq!(r.collection_temporary, 0);
            r.heap_budget = 64 * 1024 * 1024;
            r.budgets.collection_entries = n - 1;
            assert!(matches!(
                r.collection(299, &args, 4),
                Err(RuntimeError::Limit(ResourceLimit {
                    resource: "collection entries",
                    ..
                }))
            ));
            assert_eq!(r.live, live);
            assert_eq!(r.charged_bytes, charge);
            assert_eq!(r.collection_temporary, 0);
            r.budgets.collection_entries = 1_000_000;
            if n == 9 {
                r.heap_budget = charge + 24 * size_of::<u64>() - 1;
                assert!(matches!(
                    r.collection_transaction(|r| {
                        r.pattern_pieces(list, lk)?;
                        Ok(0)
                    }),
                    Err(RuntimeError::Limit(ResourceLimit {
                        resource: "String scratch bytes",
                        ..
                    }))
                ));
                assert_eq!(r.live, live);
                assert_eq!(r.charged_bytes, charge);
                assert_eq!(r.collection_temporary, 0);
                r.heap_budget = 64 * 1024 * 1024;
            }
        }
    }
}
