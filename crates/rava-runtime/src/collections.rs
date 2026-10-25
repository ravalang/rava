//! Typed, bounded collection kernels over immutable managed values.
use super::*;

impl Runtime {
    pub(super) fn temporary(&mut self, items: usize, width: usize) -> Result<(), RuntimeError> {
        let bytes = items.checked_mul(width).ok_or(RuntimeError::budget(
            "collection temporary bytes",
            self.heap_budget as u64,
            None,
        ))?;
        let reserved = self
            .collection_temporary
            .checked_add(bytes)
            .ok_or(RuntimeError::budget(
                "collection temporary bytes",
                self.heap_budget as u64,
                None,
            ))?;
        if reserved.saturating_add(self.charged_bytes) > self.heap_budget {
            return Err(RuntimeError::budget(
                "collection temporary bytes",
                self.heap_budget as u64,
                reserved.checked_add(self.charged_bytes).map(|n| n as u64),
            ));
        }
        self.collection_temporary = reserved;
        Ok(())
    }
    pub(super) fn vector<T>(&mut self, length: usize) -> Result<Vec<T>, RuntimeError> {
        self.temporary(length, std::mem::size_of::<T>())?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(length)
            .map_err(|_| RuntimeError::allocation("collection entries", Some(length as u64)))?;
        Ok(values)
    }
    pub(super) fn field_kind(&self, kind: u32, index: usize) -> Result<u32, RuntimeError> {
        self.schema(kind)?
            .fields
            .get(index)
            .and_then(|f| f.kind)
            .ok_or(RuntimeError::InvalidKind)
    }
    pub(super) fn payload_kind(&self, kind: u32, index: usize) -> Result<u32, RuntimeError> {
        self.variant_schema(kind)?
            .cases
            .get(index)
            .and_then(|f| f.payload_kind)
            .filter(|k| *k != NO_PAYLOAD)
            .ok_or(RuntimeError::InvalidKind)
    }
    pub(super) fn list_shape(&self, kind: u32) -> Result<(u32, u32), RuntimeError> {
        if self.role(kind) != 4 {
            return Err(RuntimeError::InvalidKind);
        }
        let link = self.payload_kind(kind, 1)?;
        if self.role(link) != 3 || self.field_kind(link, 1)? != kind {
            return Err(RuntimeError::InvalidKind);
        }
        Ok((link, self.field_kind(link, 0)?))
    }
    pub(super) fn list_values(
        &mut self,
        mut value: u64,
        kind: u32,
    ) -> Result<Vec<u64>, RuntimeError> {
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
            self.temporary(1, 8)?;
            values
                .try_reserve(1)
                .map_err(|_| RuntimeError::allocation("collection entries", Some(1)))?;
            values.push(head);
        }
    }
    pub(super) fn build_record(&mut self, kind: u32, values: &[u64]) -> Result<u64, RuntimeError> {
        if self.schema(kind)?.fields.len() != values.len() {
            return Err(RuntimeError::InvalidKind);
        }
        let prior = self.allow_opaque;
        self.allow_opaque = true;
        let value = self.start_record(kind);
        self.allow_opaque = prior;
        let value = value?;
        for (i, field) in values.iter().enumerate() {
            self.record_set(value, i, *field, self.field_kind(kind, i)?)?;
        }
        self.seal_record(value)
    }
    pub(super) fn build_list(&mut self, kind: u32, values: &[u64]) -> Result<u64, RuntimeError> {
        let (link_kind, element) = self.list_shape(kind)?;
        let mut list = self.new_variant(kind, 0, 0, NO_PAYLOAD)?;
        for value in values.iter().rev() {
            self.validate_value(*value, element)?;
            let link = self.build_record(link_kind, &[*value, list])?;
            list = self.new_variant(kind, 1, link, link_kind)?;
        }
        Ok(list)
    }
    pub(super) fn carrier_list(
        &mut self,
        value: u64,
        kind: u32,
    ) -> Result<(u64, u32), RuntimeError> {
        if ![9, 10].contains(&self.role(kind)) {
            return Err(RuntimeError::InvalidKind);
        }
        let list = self.field_kind(kind, 0)?;
        Ok((self.project_record(value, kind, 0, list)?, list))
    }
    pub(super) fn carrier_values(
        &mut self,
        value: u64,
        kind: u32,
    ) -> Result<(Vec<u64>, u32), RuntimeError> {
        let (list, lk) = self.carrier_list(value, kind)?;
        let (_, element) = self.list_shape(lk)?;
        Ok((self.list_values(list, lk)?, element))
    }
    fn wrap_list(&mut self, kind: u32, values: &[u64]) -> Result<u64, RuntimeError> {
        let list = self.build_list(self.field_kind(kind, 0)?, values)?;
        self.build_record(kind, &[list])
    }
    pub(super) fn expect_role(&self, kind: u32, role: u8) -> Result<(), RuntimeError> {
        if self.role(kind) == role {
            Ok(())
        } else {
            Err(RuntimeError::InvalidKind)
        }
    }
    pub(super) fn ordered_compare(
        &mut self,
        mut a: u64,
        mut b: u64,
        mut kind: u32,
    ) -> Result<i32, RuntimeError> {
        self.check_raw_comparison(kind, true)?;
        for _ in 0..4 {
            if [6, 7, 8].contains(&self.role(kind))
                || self.role(kind) == 33
                    && ["Instant", "Duration"].contains(&self.display_type(kind, ""))
            {
                let child = self.field_kind(kind, 0)?;
                a = if self.role(kind) == 33 {
                    self.rf(a, kind, 0)?
                } else {
                    self.project_record(a, kind, 0, child)?
                };
                b = if self.role(kind) == 33 {
                    self.rf(b, kind, 0)?
                } else {
                    self.project_record(b, kind, 0, child)?
                };
                kind = child;
            } else {
                break;
            }
        }
        match kind {
            0 => self.compare(a, b),
            3 => self.number_compare(a, b),
            4 => self.string_compare(a, b),
            k if k >= VARIANT_KIND_BASE => self.variant_compare(a, b),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    pub(super) fn stable_sort(
        &mut self,
        values: &mut [u64],
        kind: u32,
        key_field: Option<usize>,
        descending: bool,
    ) -> Result<(), RuntimeError> {
        if values.len() < 2 {
            return Ok(());
        }
        let mut scratch = self.vector(values.len())?;
        scratch.resize(values.len(), 0u64);
        let key_kind = key_field
            .map(|i| self.field_kind(kind, i))
            .transpose()?
            .unwrap_or(kind);
        let mut width = 1usize;
        while width < values.len() {
            for start in (0..values.len()).step_by(width.saturating_mul(2)) {
                let mid = start.saturating_add(width).min(values.len());
                let end = mid.saturating_add(width).min(values.len());
                let (mut i, mut j) = (start, mid);
                for slot in &mut scratch[start..end] {
                    let choose_left = if j == end {
                        true
                    } else if i == mid {
                        false
                    } else {
                        let (a, b) = if let Some(field) = key_field {
                            (
                                self.project_record(values[i], kind, field, key_kind)?,
                                self.project_record(values[j], kind, field, key_kind)?,
                            )
                        } else {
                            (values[i], values[j])
                        };
                        let order = self.ordered_compare(a, b, key_kind)?;
                        if descending { order >= 0 } else { order <= 0 }
                    };
                    *slot = if choose_left {
                        let value = values[i];
                        i += 1;
                        value
                    } else {
                        let value = values[j];
                        j += 1;
                        value
                    };
                }
            }
            values.copy_from_slice(&scratch);
            width = width.saturating_mul(2);
        }
        Ok(())
    }
    pub fn collection(
        &mut self,
        operation: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let count = match operation {
            136..=139 => rava_core::codec::OPERATIONS
                .iter()
                .find(|o| o.code == operation)
                .ok_or(RuntimeError::InvalidKind)?
                .parameters
                .len(),
            133..=135 => rava_core::arguments::OPERATIONS
                .iter()
                .find(|o| o.code == operation)
                .ok_or(RuntimeError::InvalidKind)?
                .parameters
                .len(),
            140..=141 => rava_core::random::OPERATIONS
                .iter()
                .find(|o| o.code == operation)
                .ok_or(RuntimeError::InvalidKind)?
                .parameters
                .len(),
            142 => rava_core::environment::OPERATIONS[0].parameters.len(),
            143 | 149..=157 => rava_core::io::OPERATIONS
                .iter()
                .chain(rava_core::io::TEST_OPERATIONS)
                .find(|o| o.code == operation)
                .ok_or(RuntimeError::InvalidKind)?
                .parameters
                .len(),
            144..=147 => rava_core::work::OPERATIONS[(operation - 144) as usize]
                .parameters
                .len(),
            158..=199 => rava_core::security::OPERATIONS
                .iter()
                .find(|o| o.code == operation)
                .ok_or(RuntimeError::InvalidKind)?
                .parameters
                .len(),
            238..=270 => rava_core::mathematics::OPERATIONS[(operation - 238) as usize]
                .parameters
                .len(),
            271..=278 => rava_core::statistics::OPERATIONS[(operation - 271) as usize]
                .parameters
                .len(),
            324..=327 => 1,
            358..=380 => rava_core::time::OPERATIONS[(operation - 358) as usize]
                .parameters
                .len(),
            352..=357 => rava_core::console::OPERATIONS[(operation - 352) as usize]
                .parameters
                .len(),
            328..=351 => rava_core::files::OPERATIONS[(operation - 328) as usize]
                .parameters
                .len(),
            // Grant narrowing: two arguments each.
            381..=388 => 2,
            // Console and file stream operations.
            389..=393 => rava_core::console::OPERATIONS
                .iter()
                .find(|op| op.code == operation)
                .map_or(0, |op| op.parameters.len()),
            394..=398 => rava_core::files::OPERATIONS
                .iter()
                .find(|op| op.code == operation)
                .map_or(0, |op| op.parameters.len()),
            445..=458 | 464..=468 => rava_core::httpserver::OPERATIONS
                .iter()
                .find(|op| op.code == operation)
                .map_or(0, |op| op.parameters.len()),
            403..=417 | 459..=463 => rava_core::httpclient::OPERATIONS
                .iter()
                .find(|op| op.code == operation)
                .map_or(0, |op| op.parameters.len()),
            418..=440 => rava_core::database::OPERATIONS
                .iter()
                .find(|op| op.code == operation)
                .map_or(0, |op| op.parameters.len()),
            442..=443 => rava_core::decisions::OPERATIONS
                .iter()
                .find(|op| op.code == operation)
                .map_or(0, |op| op.parameters.len()),
            300..=323 => rava_core::protocols::OPERATIONS[(operation - 300) as usize]
                .parameters
                .len(),
            287..=299 => rava_core::patterns::OPERATIONS[(operation - 287) as usize]
                .parameters
                .len(),
            279..=286 => rava_core::binary::OPERATIONS[(operation - 279) as usize]
                .parameters
                .len(),
            471 => 5,
            235 | 469 => rava_core::texts::OPERATIONS
                .iter()
                .find(|o| o.code == operation)
                .ok_or(RuntimeError::InvalidKind)?
                .parameters
                .len(),
            226..=234 => rava_core::bytes::OPERATIONS
                .iter()
                .find(|o| o.code == operation)
                .ok_or(RuntimeError::InvalidKind)?
                .parameters
                .len(),
            117..=132 | 200..=225 | 399 => rava_core::strings::OPERATIONS
                .iter()
                .find(|o| o.code == operation)
                .ok_or(RuntimeError::InvalidKind)?
                .parameters
                .len(),
            4..=7 | 12 | 17 | 20 | 21 => 2,
            22 => 3,
            63..=68 => 1,
            // A failed rule's evidence: its count, quantity text and positions.
            33..=62 | 69..=116 | 400..=402 | 441 | 470 => rava_core::resources::OPERATIONS
                .iter()
                .find(|o| o.code == operation)
                .ok_or(RuntimeError::InvalidKind)?
                .parameters
                .len(),
            1..=19 => 1,
            _ => return Err(RuntimeError::InvalidKind),
        };
        if args.len() != count {
            return Err(RuntimeError::InvalidKind);
        }
        for (value, kind) in &args[..count] {
            self.validate_value(*value, *kind)?;
        }
        rava_core::resources::validate_affine_operation(
            self,
            operation,
            &args.iter().map(|(_, k)| *k).collect::<Vec<_>>(),
        )
        .map_err(|_| RuntimeError::InvalidKind)?;
        self.check_semantic_copy(operation, args)?;
        self.check_raw_collection(operation, args)?;
        self.collection_transaction(|runtime| {
            runtime.collection_inner(operation, &args[..count], out)
        })
    }
    /// Start the `collection work` maximum of a pairwise scan: set from
    /// list, dictionary, checked dictionary, group and unique compare every
    /// pair of distinct keys (Design 75 decision 5). The transaction restores
    /// the previous counter.
    fn pairwise_scan(&mut self) {
        self.collection_work.get_or_insert(0);
    }
    pub(super) fn collection_transaction(
        &mut self,
        operation: impl FnOnce(&mut Self) -> Result<u64, RuntimeError>,
    ) -> Result<u64, RuntimeError> {
        let mark = self
            .frames
            .last()
            .ok_or(RuntimeError::MissingFrame)?
            .owned
            .len();
        // Only a pairwise scan sets a work maximum (Design 75 decision 5).
        let saved_work = self.collection_work.take();
        let saved_pattern_work = self.pattern_work.take();
        let saved_bytes = std::mem::take(&mut self.collection_temporary);
        self.kernels += 1;
        let result = operation(self);
        self.kernels -= 1;
        self.collection_work = saved_work;
        self.pattern_work = saved_pattern_work;
        self.collection_temporary = saved_bytes;
        if result.is_err() {
            let owned = self
                .frames
                .last_mut()
                .ok_or(RuntimeError::MissingFrame)?
                .owned
                .split_off(mark);
            for handle in owned {
                self.release(handle)?;
            }
        }
        result
    }
    fn collection_inner(
        &mut self,
        operation: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let (a, ak) = args.first().copied().unwrap_or((0, 2));
        let (b, bk) = args.get(1).copied().unwrap_or((0, 2));
        match operation {
            136..=137 => self.codec_operation(operation, args, out),
            138..=139 => self.json_operation(operation, args, out),
            133..=135 => self.arguments_operation(operation, args, out),
            140..=141 => self.random_operation(operation, args, out),
            142 => self.environment_operation(operation, args, out),
            143 | 149..=157 => self.io_operation(operation, args, out),
            144..=147 => self.work_operation(operation, args, out),
            158..=199 => self.security_operation(operation, args, out),
            117..=132 | 200..=225 | 399 => self.string_operation(operation, args, out),
            226..=234 => self.bytes_operation(operation, args, out),
            238..=270 => self.mathematics_operation(operation, args, out),
            271..=278 => self.statistics_operation(operation, args, out),
            279..=286 => self.binary_operation(operation, args, out),
            358..=380 => self.time_operation(operation, args, out),
            352..=357 | 388..=393 => self.console_operation(operation, args, out),
            328..=351 | 381..=386 | 394..=398 => self.files_operation(operation, args, out),
            387 => self.environment_operation(operation, args, out),
            403..=417 | 459..=463 => self.http_operation(operation, args, out),
            445..=458 | 464..=468 => self.http_server_operation(operation, args, out),
            418..=440 => self.database_operation(operation, args, out),
            442..=443 => self.decisions_operation(operation, args, out),
            326..=327 => self.toml_operation(operation, args, out),
            324..=325 => self.csv_operation(operation, args, out),
            300..=323 => self.protocol_operation(operation, args, out),
            287..=299 => self.pattern_operation(operation, args, out),
            235 => self.paragraph_strings(args, out),
            471 => self.intelligence_operation(operation, args, out),
            469 => self.join_text(args, out),
            33..=63 | 96..=116 => self.resource_operation(operation, args, out),
            18..=22 => self.tree_operation(operation, args, out),
            64..=68 => self.json_operation(operation, args, out),
            69..=72 => self.text_operation(operation, args, out),
            // A count in decimal digits, for a failed rule's explanation.
            400 => {
                let digits = self.ri(a, ak)?.to_string();
                self.temporary(digits.len(), 1)?;
                self.allocate_string(digits)
            }
            // The positions, from 1, of the members whose answer equals `deciding`.
            402 => {
                let held = self.list_values(a, ak)?;
                let deciding = b != 0;
                let (_, position) = self.list_shape(out)?;
                self.expect_role(position, 8)?;
                let natural = self.field_kind(position, 0)?;
                let mut positions = Vec::new();
                for (index, flag) in held.iter().enumerate() {
                    if (*flag != 0) == deciding {
                        let value = self.allocate(BigInt::from(index + 1))?;
                        let value = self.build_record(natural, &[value])?;
                        positions.push(self.build_record(position, &[value])?);
                    }
                }
                self.build_list(out, &positions)
            }
            // A Number in a string hole is written as results show it.
            441 => {
                let text = crate::number_text(self.get_number(a)?);
                self.temporary(text.len(), 1)?;
                self.allocate_string(text)
            }
            // `3 of 5 do (60%). Positions 3 and 4 do not.`: the members whose answer equals
            // `deciding` are the ones that decided the quantity.
            401 => {
                let held = self
                    .list_values(a, ak)?
                    .into_iter()
                    .map(|flag| flag != 0)
                    .collect::<Vec<_>>();
                let deciding = b != 0;
                let text = quantity_text(&held, deciding);
                self.temporary(text.len(), 1)?;
                self.allocate_string(text)
            }
            73..=95 | 470 => self.markup_operation(operation, args, out),
            1 => {
                self.pairwise_scan();
                self.expect_role(out, 9)?;
                let (_, element) = self.list_shape(ak)?;
                if self.list_shape(self.field_kind(out, 0)?)?.1 != element {
                    return Err(RuntimeError::InvalidKind);
                }
                let input = self.list_values(a, ak)?;
                let mut result = self.vector(input.len())?;
                for item in input {
                    let mut duplicate = false;
                    for previous in &result {
                        if self.values_equal(item, *previous, element)? {
                            duplicate = true;
                            break;
                        }
                    }
                    if !duplicate {
                        result.push(item);
                    }
                }
                self.wrap_list(out, &result)
            }
            2 | 3 => {
                self.pairwise_scan();
                let dictionary = if operation == 3 {
                    self.expect_role(out, 2)?;
                    self.payload_kind(out, 0)?
                } else {
                    out
                };
                self.expect_role(dictionary, 10)?;
                let (_, pair) = self.list_shape(ak)?;
                self.expect_role(pair, 3)?;
                if self.list_shape(self.field_kind(dictionary, 0)?)?.1 != pair {
                    return Err(RuntimeError::InvalidKind);
                }
                let key_kind = self.field_kind(pair, 0)?;
                let input = self.list_values(a, ak)?;
                let mut entries: Vec<u64> = self.vector(input.len())?;
                for item in input {
                    let key = self.project_record(item, pair, 0, key_kind)?;
                    let mut found = None;
                    for (index, old) in entries.iter().enumerate() {
                        let old_key = self.project_record(*old, pair, 0, key_kind)?;
                        if self.values_equal(key, old_key, key_kind)? {
                            found = Some(index);
                            break;
                        }
                    }
                    if let Some(index) = found {
                        if operation == 3 {
                            let issue_kind = self.payload_kind(out, 1)?;
                            self.expect_role(issue_kind, 17)?;
                            let issue = self.build_record(issue_kind, &[key])?;
                            return self.new_variant(out, 1, issue, issue_kind);
                        }
                        entries[index] = item;
                    } else {
                        entries.push(item);
                    }
                }
                let result = self.wrap_list(dictionary, &entries)?;
                if operation == 3 {
                    self.new_variant(out, 0, result, dictionary)
                } else {
                    Ok(result)
                }
            }
            4..=6 => {
                self.expect_role(ak, 9)?;
                if ak != bk || ak != out {
                    return Err(RuntimeError::InvalidKind);
                }
                let (left, element) = self.carrier_values(a, ak)?;
                let (right, _) = self.carrier_values(b, bk)?;
                let mut result = self.vector(left.len().saturating_add(right.len()))?;
                for item in left {
                    let mut present = false;
                    for right in &right {
                        if self.values_equal(item, *right, element)? {
                            present = true;
                            break;
                        }
                    }
                    if operation == 4 || operation == 5 && present || operation == 6 && !present {
                        result.push(item);
                    }
                }
                if operation == 4 {
                    for item in right {
                        let mut present = false;
                        for previous in &result {
                            if self.values_equal(item, *previous, element)? {
                                present = true;
                                break;
                            }
                        }
                        if !present {
                            result.push(item);
                        }
                    }
                }
                self.wrap_list(out, &result)
            }
            7 => {
                self.expect_role(bk, 9)?;
                if out != 1 {
                    return Err(RuntimeError::InvalidKind);
                }
                let (input, element) = self.carrier_values(b, bk)?;
                if element != ak {
                    return Err(RuntimeError::InvalidKind);
                }
                for item in input {
                    if self.values_equal(a, item, ak)? {
                        return Ok(1);
                    }
                }
                Ok(0)
            }
            8 => {
                self.expect_role(out, 6)?;
                let len = if self.role(ak) == 4 {
                    self.list_values(a, ak)?.len()
                } else {
                    self.carrier_values(a, ak)?.0.len()
                };
                let value = self.allocate(BigInt::from(len))?;
                self.build_record(out, &[value])
            }
            9..=11 => {
                self.expect_role(ak, if operation == 11 { 10 } else { 9 })?;
                let (list, list_kind) = self.carrier_list(a, ak)?;
                if list_kind != out {
                    return Err(RuntimeError::InvalidKind);
                }
                if operation == 9 {
                    return Ok(list);
                }
                let (mut values, element) = self.carrier_values(a, ak)?;
                self.stable_sort(
                    &mut values,
                    element,
                    if operation == 11 { Some(0) } else { None },
                    false,
                )?;
                self.build_list(out, &values)
            }
            12 => {
                self.expect_role(bk, 10)?;
                self.expect_role(out, 1)?;
                let (input, pair) = self.carrier_values(b, bk)?;
                self.expect_role(pair, 3)?;
                if self.field_kind(pair, 0)? != ak
                    || self.field_kind(pair, 1)? != self.payload_kind(out, 0)?
                {
                    return Err(RuntimeError::InvalidKind);
                }
                for item in input {
                    let key = self.project_record(item, pair, 0, ak)?;
                    if self.values_equal(key, a, ak)? {
                        let value_kind = self.field_kind(pair, 1)?;
                        let value = self.project_record(item, pair, 1, value_kind)?;
                        return self.new_variant(out, 0, value, value_kind);
                    }
                }
                self.new_variant(out, 1, 0, NO_PAYLOAD)
            }
            13..=16 => {
                let (_, pair) = self.list_shape(ak)?;
                self.expect_role(pair, 3)?;
                let key_kind = self.field_kind(pair, 0)?;
                let value_kind = self.field_kind(pair, 1)?;
                let mut input = self.list_values(a, ak)?;
                if operation <= 14 {
                    if self.list_shape(out)?.1 != value_kind {
                        return Err(RuntimeError::InvalidKind);
                    }
                    self.stable_sort(&mut input, pair, Some(0), operation == 14)?;
                    let mut values = self.vector(input.len())?;
                    for item in input {
                        values.push(self.project_record(item, pair, 1, value_kind)?);
                    }
                    return self.build_list(out, &values);
                }
                self.pairwise_scan();
                let mut keys: Vec<u64> = self.vector(input.len())?;
                let mut groups: Vec<Vec<u64>> = self.vector(input.len())?;
                for item in input {
                    let key = self.project_record(item, pair, 0, key_kind)?;
                    let value = self.project_record(item, pair, 1, value_kind)?;
                    let mut found = None;
                    for (index, old) in keys.iter().enumerate() {
                        if self.values_equal(key, *old, key_kind)? {
                            found = Some(index);
                            break;
                        }
                    }
                    if let Some(index) = found {
                        if operation == 15 {
                            self.temporary(1, 8)?;
                            groups[index].try_reserve(1).map_err(|_| {
                                RuntimeError::allocation("collection entries", Some(1))
                            })?;
                            groups[index].push(value);
                        }
                    } else {
                        keys.push(key);
                        let mut group = self.vector(1)?;
                        group.push(value);
                        groups.push(group);
                    }
                }
                let mut values = self.vector(groups.len())?;
                if operation == 15 {
                    let (_, group_kind) = self.list_shape(out)?;
                    self.expect_role(group_kind, 11)?;
                    if self.field_kind(group_kind, 0)? != key_kind {
                        return Err(RuntimeError::InvalidKind);
                    }
                    let items_kind = self.field_kind(group_kind, 1)?;
                    if self.list_shape(items_kind)?.1 != value_kind {
                        return Err(RuntimeError::InvalidKind);
                    }
                    for (key, group) in keys.into_iter().zip(groups) {
                        let items = self.build_list(items_kind, &group)?;
                        values.push(self.build_record(group_kind, &[key, items])?);
                    }
                } else {
                    if self.list_shape(out)?.1 != value_kind {
                        return Err(RuntimeError::InvalidKind);
                    }
                    values.extend(groups.into_iter().map(|g| g[0]));
                }
                self.build_list(out, &values)
            }
            17 => {
                if ak != out {
                    return Err(RuntimeError::InvalidKind);
                }
                self.expect_role(bk, 6)?;
                let n = self.project_record(b, bk, 0, 0)?;
                let limit = self.get(n)?.clone();
                let input = self.list_values(a, ak)?;
                if limit >= BigInt::from(input.len()) {
                    return Ok(a);
                }
                let digits = limit.to_u64_digits();
                if digits.0 == num_bigint::Sign::Minus {
                    return Err(RuntimeError::InvalidKind);
                }
                let n = digits.1.first().copied().unwrap_or(0) as usize;
                self.build_list(out, &input[..n])
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}

/// The counts and deciding positions of a failed quantity. Positions start at 1; at most ten
/// are written, then how many more. The share appears only when it is a whole percentage.
pub(crate) fn quantity_text(held: &[bool], deciding: bool) -> String {
    let total = held.len();
    let holders = held.iter().filter(|flag| **flag).count();
    let mut text = format!(
        "{holders} of {total} {}",
        if holders == 1 { "does" } else { "do" }
    );
    if total > 0 && (holders * 100) % total == 0 {
        text.push_str(&format!(" ({}%)", holders * 100 / total));
    }
    text.push('.');
    let positions = held
        .iter()
        .enumerate()
        .filter(|(_, flag)| **flag == deciding)
        .map(|(index, _)| index + 1)
        .collect::<Vec<_>>();
    if positions.is_empty() {
        return text;
    }
    let shown = positions
        .iter()
        .take(10)
        .map(usize::to_string)
        .collect::<Vec<_>>();
    let listed = if positions.len() > 10 {
        format!("{} and {} more", shown.join(", "), positions.len() - 10)
    } else if let Some((last, rest)) = shown.split_last()
        && !rest.is_empty()
    {
        format!("{} and {last}", rest.join(", "))
    } else {
        shown.join("")
    };
    let (noun, verb) = match (positions.len() == 1, deciding) {
        (true, false) => ("Position", "does not"),
        (true, true) => ("Position", "does"),
        (false, false) => ("Positions", "do not"),
        (false, true) => ("Positions", "do"),
    };
    text.push_str(&format!(" {noun} {listed} {verb}."));
    text
}

#[cfg(test)]
mod quantity_text_tests {
    use super::quantity_text;

    #[test]
    fn counts_share_and_deciding_positions_read_as_sentences() {
        assert_eq!(
            quantity_text(&[true, true, false, false, true], false),
            "3 of 5 do (60%). Positions 3 and 4 do not."
        );
        assert_eq!(
            quantity_text(&[true, false], false),
            "1 of 2 does (50%). Position 2 does not."
        );
        assert_eq!(
            quantity_text(&[true, false, false], true),
            "1 of 3 does. Position 1 does."
        );
        assert_eq!(quantity_text(&[false, false], true), "0 of 2 do (0%).");
        assert_eq!(quantity_text(&[], false), "0 of 0 do.");
        assert_eq!(
            quantity_text(&[false; 12], false),
            "0 of 12 do (0%). Positions 1, 2, 3, 4, 5, 6, 7, 8, 9, 10 and 2 more do not."
        );
    }
}
