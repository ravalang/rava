//! Exact numeric projection and caller-bounded traversal for imported codecs.
//! Traversal is iterative and counts shared nodes by occurrence. JSON format
//! ceilings belong to the separate Json boundary, not this admission operation.
use super::*;
use num_traits::Signed;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
enum Segment {
    Field(u64),
    Element(usize),
}

#[derive(Clone, Copy)]
enum Work {
    Visit {
        value: u64,
        depth: usize,
        segment: Option<Segment>,
    },
    List {
        value: u64,
        kind: u32,
        depth: usize,
        index: usize,
    },
    Leave(bool),
}

impl Runtime {
    /// UTF-8 byte order is scalar order for valid Strings. Compare at most 64
    /// bytes per charged block, stopping at the first distinguishing block.
    pub(super) fn codec_key_compare(&mut self, left: u64, right: u64) -> Result<i32, RuntimeError> {
        let left_len = self.get_string(left)?.len();
        let right_len = self.get_string(right)?.len();
        self.tick()?;
        for start in (0..left_len.min(right_len)).step_by(64) {
            self.codec_work(1)?;
            let end = start.saturating_add(64).min(left_len.min(right_len));
            let order = self.get_string(left)?.as_bytes()[start..end]
                .cmp(&self.get_string(right)?.as_bytes()[start..end]);
            if order != std::cmp::Ordering::Equal {
                return Ok(match order {
                    std::cmp::Ordering::Less => -1,
                    _ => 1,
                });
            }
        }
        Ok(match left_len.cmp(&right_len) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        })
    }

    pub(super) fn codec_sort_entries(
        &mut self,
        entries: &mut [u64],
        pair: u32,
    ) -> Result<(), RuntimeError> {
        if entries.len() < 2 {
            return Ok(());
        }
        let mut scratch = self.vector(entries.len())?;
        scratch.resize(entries.len(), 0);
        let mut width = 1usize;
        while width < entries.len() {
            for start in (0..entries.len()).step_by(width.saturating_mul(2)) {
                let middle = start.saturating_add(width).min(entries.len());
                let end = middle.saturating_add(width).min(entries.len());
                let (mut left, mut right) = (start, middle);
                for slot in &mut scratch[start..end] {
                    self.tick()?;
                    let choose_left = if right == end {
                        true
                    } else if left == middle {
                        false
                    } else {
                        let a = self.project_record(entries[left], pair, 0, 4)?;
                        let b = self.project_record(entries[right], pair, 0, 4)?;
                        self.codec_key_compare(a, b)? <= 0
                    };
                    *slot = if choose_left {
                        let value = entries[left];
                        left += 1;
                        value
                    } else {
                        let value = entries[right];
                        right += 1;
                        value
                    };
                }
            }
            entries.copy_from_slice(&scratch);
            width = width.saturating_mul(2);
        }
        Ok(())
    }

    /// Charge bounded linear data work before copying or examining its
    /// storage. The work follows from input sizes, so it has no per-call
    /// maximum (Design 75 decision 5); it counts toward the execution-step
    /// budget, and task cancellation is polled once per started
    /// `CANCELLATION_POLL_TICKS`.
    pub(super) fn codec_work(&mut self, units: usize) -> Result<(), RuntimeError> {
        let poll = super::budgets::CANCELLATION_POLL_TICKS;
        if self.steps / poll != self.steps.saturating_add(units as u64) / poll
            && self.task_cancellation().is_cancelled()
        {
            return Err(RuntimeError::TaskCancelled);
        }
        let next = self
            .steps
            .checked_add(units as u64)
            .ok_or_else(|| RuntimeError::budget("execution step", u64::MAX, None))?;
        if let Some(maximum) = self.limits.steps
            && next > maximum
        {
            return Err(RuntimeError::budget("execution step", maximum, Some(next)));
        }
        self.steps = next;
        Ok(())
    }

    fn codec_push<T>(&mut self, stack: &mut Vec<T>, value: T) -> Result<(), RuntimeError> {
        if stack.len() == stack.capacity() {
            let additional = stack.capacity().max(4);
            self.temporary(additional, std::mem::size_of::<T>())?;
            stack.try_reserve_exact(additional).map_err(|_| {
                RuntimeError::allocation("codec traversal entries", Some(additional as u64))
            })?;
        }
        stack.push(value);
        Ok(())
    }

    pub(super) fn codec_operation(
        &mut self,
        operation: u32,
        arguments: &[(u64, u32)],
        output: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::codec::validate_operation(
            self,
            operation,
            &arguments
                .iter()
                .map(|argument| argument.1)
                .collect::<Vec<_>>(),
            output,
        )
        .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
        match operation {
            136 => {
                let number = arguments[0].0;
                let bits = self.get_number(number)?.numer().bits()
                    + self.get_number(number)?.denom().bits();
                self.codec_work(bits.div_ceil(64) as usize)?;
                if !self.get_number(number)?.is_integer() {
                    return self.new_variant(output, 1, 0, NO_PAYLOAD);
                }
                self.temporary(bits.div_ceil(8) as usize, 1)?;
                let integer = self.allocate(self.get_number(number)?.numer().clone())?;
                self.tagged(output, 0, integer)
            }
            137 => self.codec_check_limits(arguments[0], arguments[1], output),
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    fn codec_limit_failure(
        &mut self,
        output: u32,
        boundary: usize,
        maximum: u64,
        observed: usize,
        path: &[Segment],
    ) -> Result<u64, RuntimeError> {
        let failure_kind = self.payload_kind(output, 1)?;
        let reason_kind = self.field_kind(failure_kind, 0)?;
        let context_kind = self.field_kind(failure_kind, 1)?;
        let limit_kind = self.payload_kind(reason_kind, 7)?;
        let kind_kind = self.field_kind(limit_kind, 0)?;
        let selected = self.new_variant(kind_kind, boundary, 0, NO_PAYLOAD)?;
        let observed = self.natural(self.field_kind(limit_kind, 2)?, observed)?;
        let limit = self.build_record(limit_kind, &[selected, maximum, observed])?;
        let reason = self.tagged(reason_kind, 7, limit)?;
        let list_kind = self.field_kind(context_kind, 0)?;
        let segment_kind = self.list_shape(list_kind)?.1;
        let mut segments = self.vector(path.len())?;
        for segment in path {
            let value = match *segment {
                Segment::Field(key) => self.tagged(segment_kind, 0, key)?,
                Segment::Element(index) => {
                    let index_kind = self.payload_kind(segment_kind, 1)?;
                    let natural = self.natural(self.field_kind(index_kind, 0)?, index)?;
                    let index = self.build_record(index_kind, &[natural])?;
                    self.tagged(segment_kind, 1, index)?
                }
            };
            segments.push(value);
        }
        let path = self.build_list(list_kind, &segments)?;
        let context = self.build_record(context_kind, &[path])?;
        let failure = self.build_record(failure_kind, &[reason, context])?;
        self.tagged(output, 1, failure)
    }

    fn codec_exceeded(&self, maximum: u64, observed: usize) -> Result<bool, RuntimeError> {
        Ok(BigInt::from(observed) > *self.get(maximum)?)
    }

    fn codec_count(current: usize, additional: usize) -> Result<usize, RuntimeError> {
        current
            .checked_add(additional)
            .ok_or_else(|| RuntimeError::budget("codec observed count", usize::MAX as u64, None))
    }

    fn codec_check_limits(
        &mut self,
        (tree, tree_kind): (u64, u32),
        (limits, limits_kind): (u64, u32),
        output: u32,
    ) -> Result<u64, RuntimeError> {
        let node_kind = self.field_kind(tree_kind, 0)?;
        let root = self.project_record(tree, tree_kind, 0, node_kind)?;
        let mut maximum_values = [0; 4];
        let mut maximum_integers = [0; 4];
        for index in 0..4 {
            let natural_kind = self.field_kind(limits_kind, index)?;
            maximum_values[index] =
                self.project_record(limits, limits_kind, index, natural_kind)?;
            maximum_integers[index] =
                self.project_record(maximum_values[index], natural_kind, 0, 0)?;
            if self.get(maximum_integers[index])?.is_negative() {
                return Err(RuntimeError::InvalidKind);
            }
        }
        let mut work = Vec::new();
        let mut path = Vec::new();
        let mut nodes = 0;
        let mut string_bytes = 0;
        self.codec_push(
            &mut work,
            Work::Visit {
                value: root,
                depth: 0,
                segment: None,
            },
        )?;
        while let Some(item) = work.pop() {
            self.tick()?;
            match item {
                Work::Leave(has_segment) => {
                    if has_segment {
                        path.pop().ok_or(RuntimeError::InvalidKind)?;
                    }
                }
                Work::List {
                    value,
                    kind,
                    depth,
                    index,
                } => {
                    let case = self.variant(value, kind)?.case;
                    if case == 0 {
                        continue;
                    }
                    if case != 1 {
                        return Err(RuntimeError::InvalidKind);
                    }
                    let link_kind = self.payload_kind(kind, 1)?;
                    let link = self.variant_payload(value, kind, 1, link_kind)?;
                    let head = self.project_record(link, link_kind, 0, node_kind)?;
                    let tail = self.project_record(link, link_kind, 1, kind)?;
                    self.codec_push(
                        &mut work,
                        Work::List {
                            value: tail,
                            kind,
                            depth,
                            index: Self::codec_count(index, 1)?,
                        },
                    )?;
                    self.codec_push(
                        &mut work,
                        Work::Visit {
                            value: head,
                            depth,
                            segment: Some(Segment::Element(index)),
                        },
                    )?;
                }
                Work::Visit {
                    value,
                    depth,
                    segment,
                } => {
                    if let Some(segment) = segment {
                        self.codec_push(&mut path, segment)?;
                    }
                    nodes = Self::codec_count(nodes, 1)?;
                    for (boundary, observed) in [(0, nodes), (1, depth)] {
                        if self.codec_exceeded(maximum_integers[boundary], observed)? {
                            return self.codec_limit_failure(
                                output,
                                boundary,
                                maximum_values[boundary],
                                observed,
                                &path,
                            );
                        }
                    }
                    // Key bytes belong to this child's StringBytes boundary, after
                    // its node/depth checks and before its own String contents.
                    if let Some(Segment::Field(key)) = segment {
                        let bytes = self.get_string(key)?.len();
                        self.codec_work(bytes.div_ceil(64))?;
                        string_bytes = Self::codec_count(string_bytes, bytes)?;
                        if self.codec_exceeded(maximum_integers[2], string_bytes)? {
                            return self.codec_limit_failure(
                                output,
                                2,
                                maximum_values[2],
                                string_bytes,
                                &path,
                            );
                        }
                    }
                    let case = self.variant(value, node_kind)?.case;
                    let payload = if case == 0 {
                        0
                    } else {
                        self.variant_payload(
                            value,
                            node_kind,
                            case,
                            self.payload_kind(node_kind, case)?,
                        )?
                    };
                    if case == 3 {
                        let bytes = self.get_string(payload)?.len();
                        self.codec_work(bytes.div_ceil(64))?;
                        string_bytes = Self::codec_count(string_bytes, bytes)?;
                    }
                    if self.codec_exceeded(maximum_integers[2], string_bytes)? {
                        return self.codec_limit_failure(
                            output,
                            2,
                            maximum_values[2],
                            string_bytes,
                            &path,
                        );
                    }
                    if case == 2 {
                        let decimal_kind = self.payload_kind(node_kind, 2)?;
                        let number = self.project_record(payload, decimal_kind, 0, 3)?;
                        let number = self.get_number(number)?;
                        let bits = number
                            .numer()
                            .bits()
                            .checked_add(number.denom().bits())
                            .and_then(|bits| usize::try_from(bits).ok())
                            .ok_or_else(|| {
                                RuntimeError::budget("codec number bits", usize::MAX as u64, None)
                            })?;
                        self.codec_work(bits.div_ceil(64))?;
                        if self.codec_exceeded(maximum_integers[3], bits)? {
                            return self.codec_limit_failure(
                                output,
                                3,
                                maximum_values[3],
                                bits,
                                &path,
                            );
                        }
                    }
                    self.codec_push(&mut work, Work::Leave(segment.is_some()))?;
                    match case {
                        0..=3 => {}
                        4 => {
                            let kind = self.payload_kind(node_kind, 4)?;
                            self.codec_push(
                                &mut work,
                                Work::List {
                                    value: payload,
                                    kind,
                                    depth: Self::codec_count(depth, 1)?,
                                    index: 0,
                                },
                            )?;
                        }
                        5 => {
                            let dictionary = self.payload_kind(node_kind, 5)?;
                            let (mut entries, pair) = self.carrier_values(payload, dictionary)?;
                            self.codec_sort_entries(&mut entries, pair)?;
                            // A malformed native dictionary cannot silently become a
                            // valid public object by overwriting duplicate keys.
                            for adjacent in entries.windows(2) {
                                let left = self.project_record(adjacent[0], pair, 0, 4)?;
                                let right = self.project_record(adjacent[1], pair, 0, 4)?;
                                if self.codec_key_compare(left, right)? == 0 {
                                    return Err(RuntimeError::InvalidKind);
                                }
                            }
                            for entry in entries.into_iter().rev() {
                                let key = self.project_record(entry, pair, 0, 4)?;
                                let child = self.project_record(entry, pair, 1, node_kind)?;
                                self.codec_push(
                                    &mut work,
                                    Work::Visit {
                                        value: child,
                                        depth: Self::codec_count(depth, 1)?,
                                        segment: Some(Segment::Field(key)),
                                    },
                                )?;
                            }
                        }
                        _ => return Err(RuntimeError::InvalidKind),
                    }
                }
            }
        }
        self.tagged(output, 0, 0)
    }
}
