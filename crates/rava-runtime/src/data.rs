//! Immutable dynamic-tree selection with typed cardinality and replacement results.
use super::*;

#[derive(Debug)]
enum Step {
    Wildcard,
    Field(String, Option<BigInt>),
}
#[derive(Debug)]
struct SelectorFailure {
    offset: usize,
    message: &'static str,
}
#[derive(Clone, Copy)]
struct Location {
    node: u64,
    path: Option<usize>,
}
#[derive(Clone, Copy)]
struct Edge {
    parent: u64,
    slot: u64,
    coordinate: usize,
    previous: Option<usize>,
    object: bool,
}

fn parse_selector(source: &str) -> Result<Vec<Step>, SelectorFailure> {
    let bytes = source.as_bytes();
    let mut offset = 0;
    let mut steps = Vec::new();
    let fail = |offset, message| SelectorFailure { offset, message };
    if bytes.is_empty() {
        return Err(fail(0, "selector requires a step"));
    }
    while offset < bytes.len() {
        if steps.len() >= 512 {
            return Err(fail(offset, "selector exceeds 512 steps"));
        }
        let start = offset;
        let step = if bytes[offset] == b'*' {
            offset += 1;
            Step::Wildcard
        } else {
            if !(bytes[offset].is_ascii_alphabetic() || bytes[offset] == b'_') {
                return Err(fail(offset, "expected field name or wildcard"));
            }
            offset += 1;
            while offset < bytes.len()
                && (bytes[offset].is_ascii_alphanumeric() || bytes[offset] == b'_')
            {
                offset += 1;
            }
            let name = source[start..offset].to_owned();
            let mut index = None;
            if offset < bytes.len() && bytes[offset] == b'[' {
                offset += 1;
                let digits = offset;
                while offset < bytes.len() && bytes[offset].is_ascii_digit() {
                    offset += 1;
                }
                if digits == offset {
                    return Err(fail(offset, "index requires decimal digits"));
                }
                if offset - digits > 4096 {
                    return Err(fail(digits, "index exceeds 4096 digits"));
                }
                if bytes.get(offset) != Some(&b']') {
                    return Err(fail(offset, "index requires a closing bracket"));
                }
                index =
                    Some(BigInt::parse_bytes(&bytes[digits..offset], 10).expect("decimal digits"));
                offset += 1;
            }
            Step::Field(name, index)
        };
        steps.push(step);
        if offset == bytes.len() {
            break;
        }
        let separator = offset;
        while offset < bytes.len() && matches!(bytes[offset], b' ' | b'\t') {
            offset += 1;
        }
        if bytes.get(offset) != Some(&b'>') {
            return Err(fail(separator, "expected child separator"));
        }
        offset += 1;
        while offset < bytes.len() && matches!(bytes[offset], b' ' | b'\t') {
            offset += 1;
        }
        if offset == bytes.len() {
            return Err(fail(offset, "child separator requires another step"));
        }
    }
    Ok(steps)
}

pub(super) fn finite_decimal(value: &BigRational) -> bool {
    let mut denominator = value.denom().clone();
    if let Some(power) = denominator.trailing_zeros() {
        denominator >>= power as usize;
    }
    let chunk = BigInt::from(5u32).pow(16);
    while &denominator % &chunk == BigInt::from(0) {
        denominator /= &chunk;
    }
    while &denominator % 5 == BigInt::from(0) {
        denominator /= 5;
    }
    denominator == BigInt::from(1)
}

impl Runtime {
    fn checked_nat(&mut self, value: BigInt, kind: u32) -> Result<u64, RuntimeError> {
        self.expect_role(kind, 6)?;
        let n = self.allocate(value)?;
        self.build_record(kind, &[n])
    }
    fn tree_field(&mut self, value: u64, kind: u32, index: usize) -> Result<u64, RuntimeError> {
        self.project_record(value, kind, index, self.field_kind(kind, index)?)
    }
    fn tree_payload(&mut self, value: u64, kind: u32, case: usize) -> Result<u64, RuntimeError> {
        self.variant_payload(value, kind, case, self.payload_kind(kind, case)?)
    }
    pub(super) fn tree_operation(
        &mut self,
        operation: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        match operation {
            18 => {
                if args[0].1 != 3 {
                    return Err(RuntimeError::InvalidKind);
                }
                self.expect_role(out, 2)?;
                let fd = self.payload_kind(out, 0)?;
                let issue = self.payload_kind(out, 1)?;
                self.expect_role(fd, 20)?;
                self.expect_role(issue, 32)?;
                if finite_decimal(self.get_number(args[0].0)?) {
                    let value = self.build_record(fd, &[args[0].0])?;
                    self.new_variant(out, 0, value, fd)
                } else {
                    let reason = self.new_variant(issue, 0, 0, NO_PAYLOAD)?;
                    self.new_variant(out, 1, reason, issue)
                }
            }
            19 => self.compile_tree_selector(args[0], out),
            20..=22 => self.select_tree(operation, args, out),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    fn compile_tree_selector(&mut self, input: (u64, u32), out: u32) -> Result<u64, RuntimeError> {
        if input.1 != 4 {
            return Err(RuntimeError::InvalidKind);
        }
        self.expect_role(out, 2)?;
        let selector = self.payload_kind(out, 0)?;
        self.expect_role(selector, 21)?;
        let issue = self.payload_kind(out, 1)?;
        self.expect_role(issue, 29)?;
        let length = self.get_string(input.0)?.len();
        self.temporary(length, 2)?;
        let source = self.get_string(input.0)?.to_owned();
        self.temporary(512, std::mem::size_of::<Step>())?;
        let parsed = match parse_selector(&source) {
            Ok(steps) => steps,
            Err(failure) => {
                let error_kind = self.payload_kind(issue, 0)?;
                self.expect_role(error_kind, 23)?;
                let offset = self.checked_nat(
                    BigInt::from(failure.offset),
                    self.field_kind(error_kind, 0)?,
                )?;
                let text_kind = self.field_kind(error_kind, 1)?;
                let content = self.allocate_string(failure.message.into())?;
                let explanation = self.make_plain_text(content, text_kind)?;
                let error = self.build_record(error_kind, &[offset, explanation])?;
                let reason = self.new_variant(issue, 0, error, error_kind)?;
                return self.new_variant(out, 1, reason, issue);
            }
        };
        let steps_kind = self.field_kind(selector, 0)?;
        let (_, step_kind) = self.list_shape(steps_kind)?;
        self.expect_role(step_kind, 22)?;
        let mut values = self.vector(parsed.len())?;
        for step in parsed {
            self.tick()?;
            let value = match step {
                Step::Wildcard => self.new_variant(step_kind, 0, 0, NO_PAYLOAD)?,
                Step::Field(name, None) => {
                    let name = self.allocate_string(name)?;
                    self.new_variant(step_kind, 1, name, 4)?
                }
                Step::Field(name, Some(index)) => {
                    let pair = self.payload_kind(step_kind, 2)?;
                    let name = self.allocate_string(name)?;
                    let index = self.checked_nat(index, self.field_kind(pair, 1)?)?;
                    let value = self.build_record(pair, &[name, index])?;
                    self.new_variant(step_kind, 2, value, pair)?
                }
            };
            values.push(value);
        }
        let steps = self.build_list(steps_kind, &values)?;
        let value = self.build_record(selector, &[steps])?;
        self.new_variant(out, 0, value, selector)
    }
    fn selector_steps(&mut self, value: u64, kind: u32) -> Result<Vec<Step>, RuntimeError> {
        self.expect_role(kind, 21)?;
        let list_kind = self.field_kind(kind, 0)?;
        let list = self.tree_field(value, kind, 0)?;
        let (_, step_kind) = self.list_shape(list_kind)?;
        let values = self.list_values(list, list_kind)?;
        if values.is_empty() || values.len() > 512 {
            return Err(RuntimeError::InvalidKind);
        }
        let mut steps = self.vector(values.len())?;
        for value in values {
            let step = match self.variant(value, step_kind)?.case {
                0 => Step::Wildcard,
                1 => {
                    let name = self.tree_payload(value, step_kind, 1)?;
                    let length = self.get_string(name)?.len();
                    self.temporary(length, 1)?;
                    Step::Field(self.get_string(name)?.to_owned(), None)
                }
                2 => {
                    let pair_kind = self.payload_kind(step_kind, 2)?;
                    let pair = self.tree_payload(value, step_kind, 2)?;
                    let name = self.tree_field(pair, pair_kind, 0)?;
                    let index_kind = self.field_kind(pair_kind, 1)?;
                    let index = self.tree_field(pair, pair_kind, 1)?;
                    let index = self.tree_field(index, index_kind, 0)?;
                    self.temporary(self.get_string(name)?.len(), 1)?;
                    self.temporary(self.get(index)?.bits().div_ceil(8) as usize, 1)?;
                    Step::Field(
                        self.get_string(name)?.to_owned(),
                        Some(self.get(index)?.clone()),
                    )
                }
                _ => return Err(RuntimeError::InvalidKind),
            };
            steps.push(step);
        }
        Ok(steps)
    }
    fn located_push(
        &mut self,
        next: &mut Vec<Location>,
        edges: &mut Vec<Edge>,
        parent: Location,
        node: u64,
        edge: (u64, usize, bool),
    ) -> Result<(), RuntimeError> {
        let (slot, coordinate, object) = edge;
        self.tick()?;
        self.temporary(
            1,
            std::mem::size_of::<Location>() + std::mem::size_of::<Edge>(),
        )?;
        next.try_reserve(1)
            .map_err(|_| RuntimeError::allocation("selector matches", Some(1)))?;
        edges
            .try_reserve(1)
            .map_err(|_| RuntimeError::allocation("selector path edges", Some(1)))?;
        let index = edges.len();
        edges.push(Edge {
            parent: parent.node,
            slot,
            coordinate,
            previous: parent.path,
            object,
        });
        next.push(Location {
            node,
            path: Some(index),
        });
        Ok(())
    }
    fn list_children(&mut self, node: u64, kind: u32) -> Result<Vec<u64>, RuntimeError> {
        let list_kind = self.payload_kind(kind, 4)?;
        let list = self.tree_payload(node, kind, 4)?;
        self.list_values(list, list_kind)
    }
    fn object_entries(&mut self, node: u64, kind: u32) -> Result<(Vec<u64>, u32), RuntimeError> {
        let object_kind = self.payload_kind(kind, 5)?;
        let object = self.tree_payload(node, kind, 5)?;
        self.carrier_values(object, object_kind)
    }
    fn locate_nodes(
        &mut self,
        root: u64,
        node_kind: u32,
        steps: Vec<Step>,
    ) -> Result<(Vec<Location>, Vec<Edge>), RuntimeError> {
        let mut current = self.vector(1)?;
        current.push(Location {
            node: root,
            path: None,
        });
        let mut edges = Vec::new();
        for step in steps {
            let mut next = Vec::new();
            for parent in current {
                self.tick()?;
                match &step {
                    Step::Wildcard => match self.variant(parent.node, node_kind)?.case {
                        4 => {
                            let values = self.list_children(parent.node, node_kind)?;
                            for (index, node) in values.into_iter().enumerate() {
                                self.located_push(
                                    &mut next,
                                    &mut edges,
                                    parent,
                                    node,
                                    (index as u64, index, false),
                                )?;
                            }
                        }
                        5 => {
                            let (mut entries, pair) =
                                self.object_entries(parent.node, node_kind)?;
                            self.stable_sort(&mut entries, pair, Some(0), false)?;
                            for (index, entry) in entries.into_iter().enumerate() {
                                let node = self.tree_field(entry, pair, 1)?;
                                self.located_push(
                                    &mut next,
                                    &mut edges,
                                    parent,
                                    node,
                                    (entry, index, true),
                                )?;
                            }
                        }
                        _ => {}
                    },
                    Step::Field(name, index) => {
                        if self.variant(parent.node, node_kind)?.case != 5 {
                            continue;
                        }
                        let (entries, pair) = self.object_entries(parent.node, node_kind)?;
                        for (position, entry) in entries.into_iter().enumerate() {
                            let key = self.tree_field(entry, pair, 0)?;
                            if self.get_string(key)? != name {
                                continue;
                            }
                            let node = self.tree_field(entry, pair, 1)?;
                            if let Some(index) = index {
                                if self.variant(node, node_kind)?.case != 4 {
                                    break;
                                }
                                let children = self.list_children(node, node_kind)?;
                                if index < &BigInt::from(0)
                                    || index >= &BigInt::from(children.len())
                                {
                                    break;
                                }
                                let (_, digits) = index.to_u64_digits();
                                let offset = digits.first().copied().unwrap_or(0) as usize;
                                let mut field_location = self.vector(1)?;
                                self.located_push(
                                    &mut field_location,
                                    &mut edges,
                                    parent,
                                    node,
                                    (entry, position, true),
                                )?;
                                self.located_push(
                                    &mut next,
                                    &mut edges,
                                    field_location[0],
                                    children[offset],
                                    (offset as u64, offset, false),
                                )?;
                            } else {
                                self.located_push(
                                    &mut next,
                                    &mut edges,
                                    parent,
                                    node,
                                    (entry, position, true),
                                )?;
                            }
                            break;
                        }
                    }
                }
            }
            current = next;
        }
        Ok((current, edges))
    }
    fn ambiguity(
        &mut self,
        kind: u32,
        matches: &[Location],
        edges: &[Edge],
    ) -> Result<u64, RuntimeError> {
        self.expect_role(kind, 30)?;
        let detail_kind = self.payload_kind(kind, 1)?;
        let count = self.checked_nat(
            BigInt::from(matches.len()),
            self.field_kind(detail_kind, 0)?,
        )?;
        let mut locations = self.vector(matches.len())?;
        for item in matches {
            // Scratch belongs to one location; output strings remain managed values.
            let saved_bytes = self.collection_temporary;
            let value = self.location_text(*item, edges);
            self.collection_temporary = saved_bytes;
            locations.push(self.allocate_string(value?)?);
        }
        let locations = self.build_list(self.field_kind(detail_kind, 1)?, &locations)?;
        let details = self.build_record(detail_kind, &[count, locations])?;
        self.new_variant(kind, 1, details, detail_kind)
    }
    fn location_text(&mut self, item: Location, edges: &[Edge]) -> Result<String, RuntimeError> {
        use std::fmt::Write;
        let (mut depth, mut bytes) = (0usize, 0usize);
        let mut path = item.path;
        while let Some(index) = path {
            self.tick()?;
            let edge = edges.get(index).ok_or(RuntimeError::InvalidKind)?;
            depth += 1;
            if depth > edges.len() {
                return Err(RuntimeError::InvalidKind);
            }
            let digits = edge
                .coordinate
                .checked_ilog10()
                .map_or(1, |n| n as usize + 1);
            bytes = bytes.checked_add(digits + 1).ok_or(RuntimeError::budget(
                "selector diagnostic bytes",
                usize::MAX as u64,
                None,
            ))?;
            path = edge.previous;
        }
        let mut parts = self.vector(depth)?;
        path = item.path;
        while let Some(index) = path {
            self.tick()?;
            let edge = edges.get(index).ok_or(RuntimeError::InvalidKind)?;
            parts.push(edge.coordinate);
            path = edge.previous;
        }
        self.temporary(bytes, 1)?;
        let mut value = String::new();
        value.try_reserve_exact(bytes).map_err(|_| {
            RuntimeError::allocation("selector diagnostic bytes", Some(bytes as u64))
        })?;
        for coordinate in parts.iter().rev() {
            write!(value, "/{coordinate}").map_err(|_| {
                RuntimeError::Internal(crate::checks::Check::SelectorDiagnosticFormatting)
            })?;
        }
        Ok(value)
    }
    fn replace_path(
        &mut self,
        location: Location,
        edges: &[Edge],
        node_kind: u32,
        mut replacement: u64,
    ) -> Result<u64, RuntimeError> {
        let mut path = location.path;
        while let Some(index) = path {
            self.tick()?;
            let edge = edges.get(index).copied().ok_or(RuntimeError::InvalidKind)?;
            if edge.object {
                let (mut entries, pair) = self.object_entries(edge.parent, node_kind)?;
                let index = entries
                    .iter()
                    .position(|entry| *entry == edge.slot)
                    .ok_or(RuntimeError::InvalidKind)?;
                let key = self.tree_field(entries[index], pair, 0)?;
                entries[index] = self.build_record(pair, &[key, replacement])?;
                let object_kind = self.payload_kind(node_kind, 5)?;
                let list_kind = self.field_kind(object_kind, 0)?;
                let list = self.build_list(list_kind, &entries)?;
                let object = self.build_record(object_kind, &[list])?;
                replacement = self.new_variant(node_kind, 5, object, object_kind)?;
            } else {
                let mut values = self.list_children(edge.parent, node_kind)?;
                let slot = usize::try_from(edge.slot).map_err(|_| RuntimeError::InvalidKind)?;
                *values.get_mut(slot).ok_or(RuntimeError::InvalidKind)? = replacement;
                let list_kind = self.payload_kind(node_kind, 4)?;
                let list = self.build_list(list_kind, &values)?;
                replacement = self.new_variant(node_kind, 4, list, list_kind)?;
            }
            path = edge.previous;
        }
        Ok(replacement)
    }
    fn select_tree(
        &mut self,
        operation: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let (tree, tree_kind) = args[0];
        self.expect_role(tree_kind, 19)?;
        self.expect_role(args[1].1, 21)?;
        let node_kind = self.field_kind(tree_kind, 0)?;
        if operation == 22 && args[2].1 != node_kind {
            return Err(RuntimeError::InvalidKind);
        }
        if operation == 20 {
            if self.list_shape(out)?.1 != node_kind {
                return Err(RuntimeError::InvalidKind);
            }
        } else {
            self.expect_role(out, 2)?;
            self.expect_role(self.payload_kind(out, 1)?, 30)?;
            let target = self.payload_kind(out, 0)?;
            if operation == 21 {
                self.expect_role(target, 1)?;
                if self.payload_kind(target, 0)? != node_kind {
                    return Err(RuntimeError::InvalidKind);
                }
            } else if target != tree_kind {
                return Err(RuntimeError::InvalidKind);
            }
        }
        let root = self.tree_field(tree, tree_kind, 0)?;
        let steps = self.selector_steps(args[1].0, args[1].1)?;
        let (matches, edges) = self.locate_nodes(root, node_kind, steps)?;
        if operation == 20 {
            let mut values = self.vector(matches.len())?;
            values.extend(matches.iter().map(|m| m.node));
            return self.build_list(out, &values);
        }
        let target = self.payload_kind(out, 0)?;
        let issue_kind = self.payload_kind(out, 1)?;
        if matches.len() > 1 {
            let issue = self.ambiguity(issue_kind, &matches, &edges)?;
            return self.new_variant(out, 1, issue, issue_kind);
        }
        if operation == 21 {
            let value = if let Some(item) = matches.first() {
                self.new_variant(target, 0, item.node, node_kind)?
            } else {
                self.new_variant(target, 1, 0, NO_PAYLOAD)?
            };
            self.new_variant(out, 0, value, target)
        } else if let Some(item) = matches.first() {
            let node = self.replace_path(*item, &edges, node_kind, args[2].0)?;
            let tree = self.build_record(tree_kind, &[node])?;
            self.new_variant(out, 0, tree, tree_kind)
        } else {
            let issue = self.new_variant(issue_kind, 0, 0, NO_PAYLOAD)?;
            self.new_variant(out, 1, issue, issue_kind)
        }
    }
}
