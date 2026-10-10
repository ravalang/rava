//! Checked JSON construction and rendering through managed immutable DataNode trees.
use super::*;
use rava_format::{ErrorKind, Value as Json};
fn format_error(e: rava_format::Error) -> RuntimeError {
    match e.kind {
        ErrorKind::Limit => match e.evidence {
            rava_format::Evidence::Budget {
                resource,
                maximum: Some(maximum),
                observed,
            } => RuntimeError::budget(resource, maximum as u64, observed.map(|n| n as u64)),
            rava_format::Evidence::Budget {
                resource, observed, ..
            } => RuntimeError::allocation(resource, observed.map(|n| n as u64)),
            _ => {
                RuntimeError::Internal(crate::checks::Check::JSONResourceFailureLacksBudgetEvidence)
            }
        },
        _ => RuntimeError::InvalidKind,
    }
}
fn copy_text(text: &str) -> Result<String, RuntimeError> {
    let mut value = String::new();
    value
        .try_reserve_exact(text.len())
        .map_err(|_| RuntimeError::allocation("JSON string bytes", Some(text.len() as u64)))?;
    value.push_str(text);
    Ok(value)
}
impl Runtime {
    fn json_temporary(
        &mut self,
        items: usize,
        width: usize,
        codec_boundary: bool,
    ) -> Result<(), RuntimeError> {
        if codec_boundary {
            let observed = items
                .checked_mul(width)
                .and_then(|bytes| self.collection_temporary.checked_add(bytes));
            if observed.is_none_or(|bytes| bytes > rava_format::MAX_SCRATCH) {
                return Err(RuntimeError::budget(
                    "JSON scratch bytes",
                    rava_format::MAX_SCRATCH as u64,
                    observed.map(|bytes| bytes as u64),
                ));
            }
        }
        self.temporary(items, width)
    }
    fn json_vector<T>(
        &mut self,
        length: usize,
        codec_boundary: bool,
    ) -> Result<Vec<T>, RuntimeError> {
        if !codec_boundary {
            return self.vector(length);
        }
        self.json_temporary(length, std::mem::size_of::<T>(), codec_boundary)?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(length)
            .map_err(|_| RuntimeError::allocation("JSON entries", Some(length as u64)))?;
        Ok(values)
    }
    fn json_list_values(
        &mut self,
        mut value: u64,
        kind: u32,
        codec_boundary: bool,
    ) -> Result<Vec<u64>, RuntimeError> {
        if !codec_boundary {
            return self.list_values(value, kind);
        }
        let (link_kind, element) = self.list_shape(kind)?;
        let mut values = Vec::new();
        loop {
            self.tick()?;
            let case = self.variant(value, kind)?.case;
            if case == 0 {
                return Ok(values);
            }
            if case != 1 {
                return Err(RuntimeError::InvalidKind);
            }
            if values.len() >= rava_format::MAX_NODES {
                return Err(RuntimeError::budget(
                    "JSON nodes",
                    rava_format::MAX_NODES as u64,
                    Some(values.len() as u64 + 1),
                ));
            }
            if values.len() == values.capacity() {
                let additional = values.capacity().max(4);
                self.json_temporary(additional, 8, true)?;
                values.try_reserve_exact(additional).map_err(|_| {
                    RuntimeError::allocation("JSON entries", Some(additional as u64))
                })?;
            }
            let link = self.variant_payload(value, kind, 1, link_kind)?;
            values.push(self.project_record(link, link_kind, 0, element)?);
            value = self.project_record(link, link_kind, 1, kind)?;
        }
    }
    fn json_root(&self, value: u64, kind: u32) -> Result<u64, RuntimeError> {
        self.expect_role(kind, 36)?;
        self.record(value, kind)?
            .fields
            .first()
            .copied()
            .flatten()
            .ok_or(RuntimeError::InvalidKind)
    }
    pub(super) fn json_operation(
        &mut self,
        op: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let (value, kind) = args[0];
        match op {
            138 | 139 => {
                rava_core::codec::validate_operation(self, op, &[kind], out)
                    .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
                let node = self.field_kind(kind, 0)?;
                let root = if op == 138 {
                    self.json_root(value, kind)?
                } else {
                    self.project_record(value, kind, 0, node)?
                };
                let parsed = self.json_value_mode(root, node, 0, &mut 0, op == 139, true)?;
                // Validate the complete JSON representation before exposing a tree
                // or publishing canonical Json. Counting allocates no output text.
                rava_format::rendered_len(&parsed).map_err(format_error)?;
                let root = if op == 139 {
                    self.import_json_mode(&parsed, self.field_kind(out, 0)?, true)?
                } else {
                    root
                };
                self.build_record(out, &[root])
            }
            64 => {
                self.expect_role(out, 36)?;
                self.expect_role(kind, 18)?;
                if self.field_kind(out, 0)? != kind {
                    return Err(RuntimeError::InvalidKind);
                }
                let parsed = self.json_value(value, kind, 0, &mut 0)?;
                // The same bound applies after interpolation expands a source template.
                rava_format::rendered_len(&parsed).map_err(format_error)?;
                self.build_record(out, &[value])
            }
            65 => {
                let root = self.json_root(value, kind)?;
                if out != self.field_kind(kind, 0)? {
                    return Err(RuntimeError::InvalidKind);
                }
                self.expect_role(out, 18)?;
                Ok(root)
            }
            66 => {
                if kind != 4 {
                    return Err(RuntimeError::InvalidKind);
                }
                self.expect_role(out, 2)?;
                let json = self.payload_kind(out, 0)?;
                let issue = self.payload_kind(out, 1)?;
                self.expect_role(json, 36)?;
                self.expect_role(issue, 32)?;
                let source = self.get_string(value)?;
                if source.len() > rava_format::MAX_INPUT {
                    return Err(RuntimeError::budget(
                        "JSON input bytes",
                        rava_format::MAX_INPUT as u64,
                        Some(source.len() as u64),
                    ));
                }
                // Parser scratch: strings, key lookup, bounded nodes and exact-number expansion.
                let available = self
                    .heap_budget
                    .saturating_sub(self.charged_bytes)
                    .saturating_sub(self.collection_temporary);
                let parsed =
                    match rava_format::parse_bounded(self.get_string(value)?, false, available) {
                        Ok((value, charged)) => {
                            self.temporary(charged, 1)?;
                            value
                        }
                        Err(e) => {
                            let tag = match e.kind {
                                ErrorKind::Syntax => 1,
                                ErrorKind::DuplicateKey => 2,
                                ErrorKind::NonTerminatingNumber => 0,
                                ErrorKind::UnsupportedValue => 3,
                                ErrorKind::Limit => return Err(format_error(e)),
                            };
                            let reason = self.new_variant(issue, tag, 0, NO_PAYLOAD)?;
                            return self.new_variant(out, 1, reason, issue);
                        }
                    };
                let root = self.import_json(&parsed, self.field_kind(json, 0)?)?;
                let value = self.build_record(json, &[root])?;
                self.new_variant(out, 0, value, json)
            }
            67 | 68 => {
                if out != 4 {
                    return Err(RuntimeError::InvalidKind);
                }
                let root = self.json_root(value, kind)?;
                let node = self.field_kind(kind, 0)?;
                let parsed = self.json_value(root, node, 0, &mut 0)?;
                self.temporary(rava_format::rendered_len(&parsed).map_err(format_error)?, 1)?;
                let rendered = rava_format::render(&parsed, op == 68).map_err(format_error)?;
                self.allocate_string(rendered)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    pub(super) fn import_json(&mut self, value: &Json, node: u32) -> Result<u64, RuntimeError> {
        self.import_json_mode(value, node, false)
    }
    fn import_json_mode(
        &mut self,
        value: &Json,
        node: u32,
        codec_boundary: bool,
    ) -> Result<u64, RuntimeError> {
        self.tick()?;
        self.expect_role(node, 18)?;
        let (case, payload, kind) = match value {
            Json::Null => (0, 0, NO_PAYLOAD),
            Json::Bool(b) => (1, u64::from(*b), 1),
            Json::String(s) => {
                self.json_temporary(s.len(), 1, codec_boundary)?;
                (3, self.allocate_string(copy_text(s)?)?, 4)
            }
            Json::Number(n) => {
                if codec_boundary {
                    let bytes = (n.numer().bits() + n.denom().bits()).div_ceil(8) as usize;
                    self.json_temporary(bytes, 1, true)?;
                }
                let number = self.allocate_number(n.clone())?;
                let fd = self.payload_kind(node, 2)?;
                (2, self.build_record(fd, &[number])?, fd)
            }
            Json::Array(values) => {
                let mut children = self.json_vector(values.len(), codec_boundary)?;
                for v in values {
                    children.push(self.import_json_mode(v, node, codec_boundary)?);
                }
                let list = self.payload_kind(node, 4)?;
                (4, self.build_list(list, &children)?, list)
            }
            Json::Object(values) => {
                let dictionary = self.payload_kind(node, 5)?;
                let list = self.field_kind(dictionary, 0)?;
                let pair = self.list_shape(list)?.1;
                let mut entries = self.json_vector(values.len(), codec_boundary)?;
                for (k, v) in values {
                    self.json_temporary(k.len(), 1, codec_boundary)?;
                    let key = self.allocate_string(copy_text(k)?)?;
                    let value = self.import_json_mode(v, node, codec_boundary)?;
                    entries.push(self.build_record(pair, &[key, value])?);
                }
                let list = self.build_list(list, &entries)?;
                (5, self.build_record(dictionary, &[list])?, dictionary)
            }
            Json::Hole(..) => return Err(RuntimeError::InvalidKind),
        };
        self.new_variant(node, case, payload, kind)
    }
    pub(super) fn json_value(
        &mut self,
        value: u64,
        node: u32,
        depth: usize,
        nodes: &mut usize,
    ) -> Result<Json, RuntimeError> {
        self.json_value_mode(value, node, depth, nodes, false, false)
    }
    fn json_value_mode(
        &mut self,
        value: u64,
        node: u32,
        depth: usize,
        nodes: &mut usize,
        canonical: bool,
        codec_boundary: bool,
    ) -> Result<Json, RuntimeError> {
        self.tick()?;
        *nodes += 1;
        if *nodes > rava_format::MAX_NODES {
            return Err(RuntimeError::budget(
                "JSON nodes",
                rava_format::MAX_NODES as u64,
                Some(*nodes as u64),
            ));
        }
        self.expect_role(node, 18)?;
        let variant = self.variant(value, node)?;
        let case = variant.case;
        let payload = if case == 0 {
            0
        } else {
            self.variant_payload(value, node, case, self.payload_kind(node, case)?)?
        };
        Ok(match case {
            0 => Json::Null,
            1 => Json::Bool(payload != 0),
            2 => {
                let fd = self.payload_kind(node, 2)?;
                let n = self.project_record(payload, fd, 0, 3)?;
                if codec_boundary {
                    let bits =
                        self.get_number(n)?.numer().bits() + self.get_number(n)?.denom().bits();
                    self.codec_work(bits.div_ceil(64) as usize)?;
                }
                self.json_temporary(
                    (self.get_number(n)?.numer().bits() + self.get_number(n)?.denom().bits())
                        .div_ceil(8) as usize,
                    32,
                    codec_boundary,
                )?;
                self.json_temporary(512, 1, codec_boundary)?;
                Json::Number(self.get_number(n)?.clone())
            }
            3 => {
                if codec_boundary {
                    self.codec_work(self.get_string(payload)?.len().div_ceil(64))?;
                }
                self.json_temporary(self.get_string(payload)?.len(), 1, codec_boundary)?;
                Json::String(copy_text(self.get_string(payload)?)?)
            }
            4 | 5 => {
                if depth >= rava_format::MAX_DEPTH {
                    return Err(RuntimeError::budget(
                        "JSON nesting levels",
                        rava_format::MAX_DEPTH as u64,
                        Some(depth as u64 + 1),
                    ));
                }
                if case == 4 {
                    let list = self.payload_kind(node, 4)?;
                    let values = self.json_list_values(payload, list, codec_boundary)?;
                    if values.len() > rava_format::MAX_NODES {
                        return Err(RuntimeError::budget(
                            "JSON nodes",
                            rava_format::MAX_NODES as u64,
                            Some(values.len() as u64),
                        ));
                    }
                    let mut children = self.json_vector(values.len(), codec_boundary)?;
                    for v in values {
                        children.push(self.json_value_mode(
                            v,
                            node,
                            depth + 1,
                            nodes,
                            canonical,
                            codec_boundary,
                        )?);
                    }
                    Json::Array(children)
                } else {
                    let dictionary = self.payload_kind(node, 5)?;
                    let (list, list_kind) = self.carrier_list(payload, dictionary)?;
                    let pair = self.list_shape(list_kind)?.1;
                    let mut values = self.json_list_values(list, list_kind, codec_boundary)?;
                    if values.len() > rava_format::MAX_NODES {
                        return Err(RuntimeError::budget(
                            "JSON nodes",
                            rava_format::MAX_NODES as u64,
                            Some(values.len() as u64),
                        ));
                    }
                    if canonical {
                        // Sorting reserves one u64 per entry. Check the format
                        // scratch ceiling before its own managed-budget admission.
                        if self
                            .collection_temporary
                            .saturating_add(values.len().saturating_mul(8))
                            > rava_format::MAX_SCRATCH
                        {
                            return Err(RuntimeError::budget(
                                "JSON scratch bytes",
                                rava_format::MAX_SCRATCH as u64,
                                None,
                            ));
                        }
                        self.codec_sort_entries(&mut values, pair)?;
                    }
                    let mut entries = self.json_vector(values.len(), codec_boundary)?;
                    let mut keys = std::collections::HashSet::new();
                    self.json_temporary(values.len(), 64, codec_boundary)?;
                    keys.try_reserve(values.len()).map_err(|_| {
                        RuntimeError::allocation("JSON key entries", Some(values.len() as u64))
                    })?;
                    for entry in values {
                        let key = self.project_record(entry, pair, 0, 4)?;
                        if codec_boundary {
                            self.codec_work(self.get_string(key)?.len().div_ceil(64))?;
                        }
                        self.json_temporary(self.get_string(key)?.len(), 2, codec_boundary)?;
                        let key = copy_text(self.get_string(key)?)?;
                        if !keys.insert(copy_text(&key)?) {
                            return Err(RuntimeError::InvalidKind);
                        }
                        let value = self.project_record(entry, pair, 1, node)?;
                        let value = self.json_value_mode(
                            value,
                            node,
                            depth + 1,
                            nodes,
                            canonical,
                            codec_boundary,
                        )?;
                        entries.push((key, value));
                    }
                    Json::Object(entries)
                }
            }
            _ => return Err(RuntimeError::InvalidKind),
        })
    }
}
