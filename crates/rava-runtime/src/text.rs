//! Checked, immutable structured Text. Walk logical occurrences without cloning subtrees.
use super::*;
const MAX_DEPTH: usize = 128;
const MAX_NODES: usize = 16_384;
const MAX_BYTES: usize = 1_048_576;

struct Walk {
    nodes: usize,
    bytes: usize,
    output: usize,
    paragraphs: usize,
    leaves: usize,
    join_next: bool,
    depth: usize,
    available: usize,
    issue: Option<usize>,
    /// The output offset where each paragraph starts, recorded on the
    /// copying pass of `paragraph strings`.
    starts: Option<Vec<usize>>,
}
impl Walk {
    fn new(available: usize) -> Self {
        Self {
            nodes: 0,
            bytes: 0,
            output: 0,
            paragraphs: 0,
            leaves: 0,
            join_next: false,
            depth: 0,
            available,
            issue: None,
            starts: None,
        }
    }
    fn node(&mut self, depth: usize) -> Result<(), RuntimeError> {
        self.nodes += 1;
        self.depth = self.depth.max(depth);
        if depth > MAX_DEPTH {
            return Err(RuntimeError::budget(
                "Text nesting levels",
                MAX_DEPTH as u64,
                Some(depth as u64),
            ));
        }
        if self.nodes > MAX_NODES {
            return Err(RuntimeError::budget(
                "Text nodes",
                MAX_NODES as u64,
                Some(self.nodes as u64),
            ));
        }
        if self.depth * 256 > self.available {
            return Err(RuntimeError::budget(
                "Text traversal scratch bytes",
                self.available as u64,
                Some((self.depth * 256) as u64),
            ));
        }
        Ok(())
    }
    fn bytes(&mut self, len: usize) -> Result<(), RuntimeError> {
        self.bytes = self.bytes.checked_add(len).ok_or(RuntimeError::budget(
            "Text bytes",
            MAX_BYTES as u64,
            None,
        ))?;
        if self.bytes > MAX_BYTES {
            return Err(RuntimeError::budget(
                "Text bytes",
                MAX_BYTES as u64,
                Some(self.bytes as u64),
            ));
        }
        Ok(())
    }
    fn emit(&mut self, text: &str, output: &mut Option<&mut String>) -> Result<(), RuntimeError> {
        self.output = self
            .output
            .checked_add(text.len())
            .ok_or(RuntimeError::budget("Text output", MAX_BYTES as u64, None))?;
        if self.output > MAX_BYTES {
            return Err(RuntimeError::budget(
                "Text output",
                MAX_BYTES as u64,
                Some(self.output as u64),
            ));
        }
        if let Some(out) = output {
            out.push_str(text);
        }
        Ok(())
    }
}
fn metadata_name(s: &str, maximum: usize) -> bool {
    !s.is_empty() && s.chars().count() <= maximum && !s.chars().any(char::is_control)
}
impl Runtime {
    fn text_payload(
        &self,
        value: u64,
        kind: u32,
        case: usize,
        payload_kind: u32,
    ) -> Result<u64, RuntimeError> {
        let node = self.variant(value, kind)?;
        if node.case != case || self.payload_kind(kind, case)? != payload_kind {
            return Err(RuntimeError::InvalidKind);
        }
        let payload = node.payload.ok_or(RuntimeError::InvalidKind)?;
        self.validate_value(payload, payload_kind)?;
        Ok(payload)
    }
    fn text_available(&self) -> usize {
        self.heap_budget
            .saturating_sub(self.charged_bytes)
            .saturating_sub(self.collection_temporary)
    }
    fn text_list_next(
        &self,
        value: &mut u64,
        kind: u32,
        walk: &mut Walk,
    ) -> Result<Option<(u64, u32)>, RuntimeError> {
        let variant = self.variant(*value, kind)?;
        if variant.case == 0 {
            return Ok(None);
        }
        if variant.case != 1 {
            return Err(RuntimeError::InvalidKind);
        }
        // Count links as well as content nodes: cyclic ABI lists terminate at the bound.
        walk.node(0)?;
        let link_kind = self.payload_kind(kind, 1)?;
        let link = self.text_payload(*value, kind, 1, link_kind)?;
        let element = self.field_kind(link_kind, 0)?;
        let head = self.rf(link, link_kind, 0)?;
        *value = self.rf(link, link_kind, 1)?;
        self.validate_value(head, element)?;
        Ok(Some((head, element)))
    }
    fn text_annotations(
        &self,
        mut value: u64,
        kind: u32,
        walk: &mut Walk,
        depth: usize,
    ) -> Result<(), RuntimeError> {
        while let Some((v, k)) = self.text_list_next(&mut value, kind, walk)? {
            walk.node(depth)?;
            let name = self.get_string(self.rf(v, k, 0)?)?;
            let data = self.get_string(self.rf(v, k, 1)?)?;
            walk.bytes(name.len())?;
            walk.bytes(data.len())?;
            if !metadata_name(name, 128) {
                walk.issue.get_or_insert(1);
                return Ok(());
            }
        }
        Ok(())
    }
    fn text_provenance(
        &self,
        mut value: u64,
        kind: u32,
        walk: &mut Walk,
        depth: usize,
    ) -> Result<(), RuntimeError> {
        while let Some((v, k)) = self.text_list_next(&mut value, kind, walk)? {
            walk.node(depth)?;
            for i in 0..2 {
                let data = self.get_string(self.rf(v, k, i)?)?;
                walk.bytes(data.len())?;
                if !metadata_name(data, 256) {
                    walk.issue.get_or_insert(2);
                    return Ok(());
                }
            }
            let option = self.field_kind(k, 2)?;
            let reference = self.rf(v, k, 2)?;
            match self.variant(reference, option)?.case {
                0 => {
                    let string = self.text_payload(reference, option, 0, 4)?;
                    let data = self.get_string(string)?;
                    walk.bytes(data.len())?;
                    if !metadata_name(data, 4096) {
                        walk.issue.get_or_insert(2);
                        return Ok(());
                    }
                }
                1 => {}
                _ => return Err(RuntimeError::InvalidKind),
            }
        }
        Ok(())
    }
    fn text_fields(
        &self,
        values: [u64; 4],
        kind: u32,
        walk: &mut Walk,
        depth: usize,
        output: &mut Option<&mut String>,
    ) -> Result<(), RuntimeError> {
        walk.node(depth)?;
        let language = self.get_string(values[1])?;
        walk.bytes(language.len())?;
        if !rava_format::text::valid_language(language) {
            walk.issue.get_or_insert(0);
            return Ok(());
        }
        self.text_annotations(values[2], self.field_kind(kind, 2)?, walk, depth + 1)?;
        if walk.issue.is_some() {
            return Ok(());
        }
        self.text_provenance(values[3], self.field_kind(kind, 3)?, walk, depth + 1)?;
        if walk.issue.is_some() {
            return Ok(());
        }
        let list = self.field_kind(kind, 0)?;
        let mut content = values[0];
        while let Some((v, k)) = self.text_list_next(&mut content, list, walk)? {
            walk.node(depth + 1)?;
            let case = self.variant(v, k)?.case;
            let payload_kind = self.payload_kind(k, case)?;
            let payload = self.text_payload(v, k, case, payload_kind)?;
            match case {
                0 => {
                    let joins_previous = walk.join_next && walk.paragraphs > 0;
                    walk.join_next = false;
                    walk.leaves += 1;
                    if !joins_previous {
                        if walk.paragraphs > 0 {
                            walk.emit("\n\n", output)?;
                        }
                        walk.paragraphs += 1;
                        if let Some(starts) = walk.starts.as_mut() {
                            starts.push(walk.output);
                        }
                    }
                    self.text_inlines(payload, payload_kind, walk, depth + 2, output)?;
                }
                1 => self.text_document(payload, payload_kind, walk, depth + 2, output)?,
                2 => self.text_joined(payload, payload_kind, walk, depth + 2, output)?,
                _ => return Err(RuntimeError::InvalidKind),
            }
            if walk.issue.is_some() {
                return Ok(());
            }
        }
        Ok(())
    }
    fn text_joined(
        &self,
        mut pieces: u64,
        list: u32,
        walk: &mut Walk,
        depth: usize,
        output: &mut Option<&mut String>,
    ) -> Result<(), RuntimeError> {
        let before = walk.leaves;
        let incoming = walk.join_next;
        while let Some((piece, kind)) = self.text_list_next(&mut pieces, list, walk)? {
            if walk.leaves > before {
                walk.join_next = true;
            }
            self.text_document(piece, kind, walk, depth, output)?;
            if walk.issue.is_some() {
                return Ok(());
            }
        }
        // An empty Joined block cannot consume an enclosing join boundary.
        walk.join_next = if walk.leaves == before {
            incoming
        } else {
            false
        };
        Ok(())
    }

    pub(super) fn join_text(&mut self, args: &[(u64, u32)], out: u32) -> Result<u64, RuntimeError> {
        rava_core::texts::validate_operation(
            self,
            469,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let (pieces, list) = args[0];
        let mut cursor = pieces;
        let mut first_language = None;
        let mut same = true;
        let mut scan = Walk::new(self.text_available());
        while let Some((piece, kind)) = self.text_list_next(&mut cursor, list, &mut scan)? {
            let language = self.rf(piece, kind, 1)?;
            if let Some(first) = first_language {
                same &= self.get_string(first)? == self.get_string(language)?;
            } else {
                self.get_string(language)?;
                first_language = Some(language);
            }
        }
        let shared_language = first_language.filter(|_| same);
        let mut walk = Walk::new(self.text_available());
        walk.node(0)?;
        walk.bytes(match shared_language {
            Some(value) => self.get_string(value)?.len(),
            None => 3,
        })?;
        if first_language.is_some() {
            walk.node(0)?; // The result's content-list link.
            walk.node(1)?; // Its Joined block.
            self.text_joined(pieces, list, &mut walk, 2, &mut None)?;
        }
        if walk.issue.is_some() {
            return Err(RuntimeError::InvalidKind);
        }
        let language = match shared_language {
            Some(value) => value,
            None => self.allocate_string("und".into())?,
        };
        let blocks = self.field_kind(out, 0)?;
        let content = if first_language.is_some() {
            let block = self.list_shape(blocks)?.1;
            let joined = self.new_variant(block, 2, pieces, list)?;
            self.build_list(blocks, &[joined])?
        } else {
            self.build_list(blocks, &[])?
        };
        let annotations = self.build_list(self.field_kind(out, 2)?, &[])?;
        let provenance = self.build_list(self.field_kind(out, 3)?, &[])?;
        self.build_record(out, &[content, language, annotations, provenance])
    }
    fn text_document(
        &self,
        value: u64,
        kind: u32,
        walk: &mut Walk,
        depth: usize,
        output: &mut Option<&mut String>,
    ) -> Result<(), RuntimeError> {
        self.expect_role(kind, 16)?;
        self.text_fields(
            [
                self.rf(value, kind, 0)?,
                self.rf(value, kind, 1)?,
                self.rf(value, kind, 2)?,
                self.rf(value, kind, 3)?,
            ],
            kind,
            walk,
            depth,
            output,
        )
    }
    fn text_inlines(
        &self,
        mut value: u64,
        list: u32,
        walk: &mut Walk,
        depth: usize,
        output: &mut Option<&mut String>,
    ) -> Result<(), RuntimeError> {
        // Empty lists still enter the bounded nesting context.
        walk.node(depth)?;
        while let Some((v, k)) = self.text_list_next(&mut value, list, walk)? {
            walk.node(depth)?;
            let case = self.variant(v, k)?.case;
            match case {
                0 => {
                    let text = self.get_string(self.text_payload(v, k, 0, 4)?)?;
                    walk.bytes(text.len())?;
                    walk.emit(text, output)?;
                }
                1 => {
                    let span_kind = self.payload_kind(k, 1)?;
                    let span = self.text_payload(v, k, 1, span_kind)?;
                    walk.node(depth + 1)?;
                    self.text_annotations(
                        self.rf(span, span_kind, 1)?,
                        self.field_kind(span_kind, 1)?,
                        walk,
                        depth + 2,
                    )?;
                    if walk.issue.is_some() {
                        return Ok(());
                    }
                    self.text_inlines(
                        self.rf(span, span_kind, 0)?,
                        self.field_kind(span_kind, 0)?,
                        walk,
                        depth + 2,
                        output,
                    )?;
                }
                2 => {
                    walk.emit("\n", output)?;
                }
                _ => return Err(RuntimeError::InvalidKind),
            }
            if walk.issue.is_some() {
                return Ok(());
            }
        }
        Ok(())
    }
    pub(super) fn text_projection(&self, value: u64, kind: u32) -> Result<String, RuntimeError> {
        let mut walk = Walk::new(self.text_available());
        self.text_document(value, kind, &mut walk, 0, &mut None)?;
        if walk.issue.is_some() {
            return Err(RuntimeError::InvalidKind);
        }
        if walk.output + walk.depth * 256 > walk.available {
            return Err(RuntimeError::budget(
                "Text projection scratch bytes",
                walk.available as u64,
                Some((walk.output + walk.depth * 256) as u64),
            ));
        }
        let mut result = String::new();
        result
            .try_reserve_exact(walk.output)
            .map_err(|_| RuntimeError::allocation("Text output bytes", Some(walk.output as u64)))?;
        let mut second = Walk::new(walk.available);
        self.text_document(value, kind, &mut second, 0, &mut Some(&mut result))?;
        Ok(result)
    }
    /// `paragraph strings` (Design 72 decision 9): one String per paragraph,
    /// cut from the plain-text projection at the recorded paragraph starts,
    /// so the two projections agree by construction.
    pub(super) fn paragraph_strings(
        &mut self,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::texts::validate_operation(
            self,
            235,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let (value, kind) = args[0];
        let mut walk = Walk::new(self.text_available());
        self.text_document(value, kind, &mut walk, 0, &mut None)?;
        if walk.issue.is_some() {
            return Err(RuntimeError::InvalidKind);
        }
        let scratch = walk.output + walk.paragraphs * std::mem::size_of::<usize>();
        if scratch + walk.depth * 256 > walk.available {
            return Err(RuntimeError::budget(
                "Text projection scratch bytes",
                walk.available as u64,
                Some((scratch + walk.depth * 256) as u64),
            ));
        }
        let mut result = String::new();
        result
            .try_reserve_exact(walk.output)
            .map_err(|_| RuntimeError::allocation("Text output bytes", Some(walk.output as u64)))?;
        let mut starts = Vec::new();
        starts.try_reserve_exact(walk.paragraphs).map_err(|_| {
            RuntimeError::allocation("Text paragraphs", Some(walk.paragraphs as u64))
        })?;
        let mut second = Walk::new(walk.available);
        second.starts = Some(starts);
        self.text_document(value, kind, &mut second, 0, &mut Some(&mut result))?;
        let starts = second.starts.take().unwrap_or_default();
        self.temporary(
            result.len() + starts.len() * std::mem::size_of::<usize>(),
            1,
        )?;
        self.codec_work(result.len())?;
        let mut values = self.vector(starts.len())?;
        for (position, start) in starts.iter().enumerate() {
            // Each later paragraph follows its "\n\n" separator.
            let end = starts
                .get(position + 1)
                .map_or(result.len(), |next| next - 2);
            values.push(self.allocate_string(result[*start..end].to_owned())?);
        }
        self.build_list(out, &values)
    }
    pub(super) fn make_plain_text(&mut self, value: u64, kind: u32) -> Result<u64, RuntimeError> {
        self.expect_role(kind, 16)?;
        let length = self.get_string(value)?.len();
        if length > MAX_BYTES - 3 {
            return Err(RuntimeError::budget(
                "Text bytes",
                MAX_BYTES as u64,
                Some(length as u64 + 3),
            ));
        }
        let blocks = self.field_kind(kind, 0)?;
        let block = self.list_shape(blocks)?.1;
        let inlines = self.payload_kind(block, 0)?;
        let inline = self.list_shape(inlines)?.1;
        let literal = self.new_variant(inline, 0, value, 4)?;
        let children = self.build_list(inlines, &[literal])?;
        let paragraph = self.new_variant(block, 0, children, inlines)?;
        let content = self.build_list(blocks, &[paragraph])?;
        let language = self.allocate_string("und".into())?;
        let annotations = self.build_list(self.field_kind(kind, 2)?, &[])?;
        let provenance = self.build_list(self.field_kind(kind, 3)?, &[])?;
        self.build_record(kind, &[content, language, annotations, provenance])
    }
    fn text_issue(
        &mut self,
        out: u32,
        case: usize,
        payload: Option<u64>,
    ) -> Result<u64, RuntimeError> {
        let issue = self.payload_kind(out, 1)?;
        let payload_kind = if payload.is_some() {
            self.payload_kind(issue, case)?
        } else {
            NO_PAYLOAD
        };
        let reason = self.new_variant(issue, case, payload.unwrap_or(0), payload_kind)?;
        self.new_variant(out, 1, reason, issue)
    }
    pub(super) fn text_operation(
        &mut self,
        op: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::resources::validate_operation(
            self,
            op,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|_| RuntimeError::InvalidKind)?;
        match op {
            69 => self.make_plain_text(args[0].0, out),
            71 => {
                let result = self.text_projection(args[0].0, args[0].1)?;
                self.temporary(result.len(), 1)?;
                self.allocate_string(result)
            }
            70 => {
                let kind = self.payload_kind(out, 0)?;
                let mut values = [args[0].0, args[1].0, args[2].0, args[3].0];
                let mut walk = Walk::new(self.text_available());
                self.text_fields(values, kind, &mut walk, 0, &mut None)?;
                if let Some(issue) = walk.issue {
                    return self.text_issue(out, issue, None);
                }
                self.temporary(self.get_string(values[1])?.len(), 1)?;
                let language = self.get_string(values[1])?.to_ascii_lowercase();
                values[1] = self.allocate_string(language)?;
                let value = self.build_record(kind, &values)?;
                self.new_variant(out, 0, value, kind)
            }
            72 => {
                let kind = self.payload_kind(out, 0)?;
                for &(value, k) in &args[..2] {
                    let mut walk = Walk::new(self.text_available());
                    self.text_document(value, k, &mut walk, 0, &mut None)?;
                    if walk.issue.is_some() {
                        return Err(RuntimeError::InvalidKind);
                    }
                }
                let first_language = self.rf(args[0].0, kind, 1)?;
                let second_language = self.rf(args[1].0, kind, 1)?;
                let same = self.get_string(first_language)? == self.get_string(second_language)?;
                let policy = self.variant(args[2].0, args[2].1)?.case;
                if policy == 0 && !same {
                    let issue = self.payload_kind(out, 1)?;
                    let pair = self.payload_kind(issue, 3)?;
                    let languages = self.build_record(pair, &[first_language, second_language])?;
                    return self.text_issue(out, 3, Some(languages));
                }
                if policy > 1 {
                    return Err(RuntimeError::InvalidKind);
                }
                // Preflight the future root and both logical Section occurrences before
                // allocating any wrappers. The descendants remain physically shared.
                let mut walk = Walk::new(self.text_available());
                walk.node(0)?;
                walk.bytes(if same {
                    self.get_string(first_language)?.len()
                } else {
                    3
                })?;
                for &(value, child_kind) in &args[..2] {
                    walk.node(0)?; // List link.
                    walk.node(1)?; // Section block.
                    self.text_document(value, child_kind, &mut walk, 2, &mut None)?;
                }
                if walk.issue.is_some() {
                    return Err(RuntimeError::InvalidKind);
                }
                let language = if same {
                    first_language
                } else {
                    self.allocate_string("und".into())?
                };
                let list = self.field_kind(kind, 0)?;
                let block = self.list_shape(list)?.1;
                let first = self.new_variant(block, 1, args[0].0, kind)?;
                let second = self.new_variant(block, 1, args[1].0, kind)?;
                let content = self.build_list(list, &[first, second])?;
                let annotations = self.build_list(self.field_kind(kind, 2)?, &[])?;
                let provenance = self.build_list(self.field_kind(kind, 3)?, &[])?;
                let fields = [content, language, annotations, provenance];
                let result = self.build_record(kind, &fields)?;
                self.new_variant(out, 0, result, kind)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_core::resources::{Pattern, shape};
    use std::collections::BTreeMap;
    struct World {
        r: Runtime,
        kinds: BTreeMap<String, u32>,
        nr: u32,
        nv: u32,
    }
    impl World {
        fn new(heap: usize) -> Self {
            Self {
                r: Runtime::with_heap_budget(Limits::default(), heap),
                kinds: BTreeMap::new(),
                nr: RECORD_KIND_BASE,
                nv: VARIANT_KIND_BASE,
            }
        }
        fn kind(&mut self, text: &str) -> u32 {
            if text == "String" {
                return 4;
            }
            if let Some(k) = self.kinds.get(text) {
                return *k;
            }
            let p = Pattern::try_parse(text).unwrap();
            let generic = |p: &Pattern| -> String {
                fn print(p: &Pattern) -> String {
                    if p.arguments.is_empty() {
                        p.name.clone()
                    } else {
                        format!(
                            "{}<{}>",
                            p.name,
                            p.arguments.iter().map(print).collect::<Vec<_>>().join(",")
                        )
                    }
                }
                print(p)
            };
            let (variant, role, fields): (bool, u32, Vec<(String, String)>) = match p.name.as_str()
            {
                "List" => (
                    true,
                    4,
                    vec![
                        ("Empty".into(), "".into()),
                        (
                            "Cons".into(),
                            format!("Pair<{},{}>", generic(&p.arguments[0]), text),
                        ),
                    ],
                ),
                "Pair" => (
                    false,
                    3,
                    vec![
                        ("left".into(), generic(&p.arguments[0])),
                        ("right".into(), generic(&p.arguments[1])),
                    ],
                ),
                "Option" => (
                    true,
                    1,
                    vec![
                        ("Present".into(), generic(&p.arguments[0])),
                        ("Absent".into(), "".into()),
                    ],
                ),
                "Outcome" => (
                    true,
                    2,
                    vec![
                        ("Perfect".into(), generic(&p.arguments[0])),
                        ("Imperfect".into(), generic(&p.arguments[1])),
                    ],
                ),
                _ => {
                    let s = shape(&p.name).unwrap();
                    (
                        s.kind == "variant",
                        if s.name == "Text" {
                            16
                        } else if s.kind == "variant" {
                            35
                        } else {
                            34
                        },
                        s.fields
                            .iter()
                            .map(|(n, t)| (n.to_string(), t.to_string()))
                            .collect(),
                    )
                }
            };
            let k = if variant {
                let k = self.nv;
                self.nv += 1;
                k
            } else {
                let k = self.nr;
                self.nr += 1;
                k
            };
            self.kinds.insert(text.into(), k);
            if variant {
                self.r.variant_schema_begin(k, fields.len()).unwrap();
            } else {
                self.r.schema_begin(k, fields.len()).unwrap();
            }
            self.r.type_role(k, role).unwrap();
            for c in p.name.chars() {
                self.r.type_label(k, c as u32).unwrap();
            }
            for c in format!("Schema{k}").chars() {
                if variant {
                    self.r.variant_schema_name(k, None, c as u32).unwrap();
                } else {
                    self.r.schema_name(k, None, c as u32).unwrap();
                }
            }
            for (i, (name, ty)) in fields.iter().enumerate() {
                let child = if ty.is_empty() {
                    NO_PAYLOAD
                } else {
                    self.kind(ty)
                };
                if variant {
                    self.r.variant_schema_case(k, i, child).unwrap();
                } else {
                    self.r.schema_field(k, i, child).unwrap();
                }
                for c in name.chars() {
                    if variant {
                        self.r.variant_schema_name(k, Some(i), c as u32).unwrap();
                    } else {
                        self.r.schema_name(k, Some(i), c as u32).unwrap();
                    }
                }
            }
            k
        }
        fn ready(heap: usize) -> Self {
            let mut w = Self::new(heap);
            w.kind("Outcome<Text,TextIssue>");
            w.kind("TextLanguagePolicy");
            w.kind("List<String>");
            w.r.seal_schemas().unwrap();
            w.r.enter().unwrap();
            w
        }
        fn plain(&mut self, s: &str) -> u64 {
            let string = self.r.allocate_string(s.into()).unwrap();
            self.r
                .collection(69, &[(string, 4)], self.kinds["Text"])
                .unwrap()
        }
        fn policy(&mut self, case: usize) -> u64 {
            self.r
                .new_variant(self.kinds["TextLanguagePolicy"], case, 0, NO_PAYLOAD)
                .unwrap()
        }
        fn compose(&mut self, a: u64, b: u64, policy: u64) -> Result<u64, RuntimeError> {
            self.r.collection(
                72,
                &[
                    (a, self.kinds["Text"]),
                    (b, self.kinds["Text"]),
                    (policy, self.kinds["TextLanguagePolicy"]),
                ],
                self.kinds["Outcome<Text,TextIssue>"],
            )
        }
        fn joined(&mut self, pieces: &[u64]) -> Result<u64, RuntimeError> {
            let list = self.kinds["List<Text>"];
            let values = self.r.build_list(list, pieces)?;
            self.r
                .collection(469, &[(values, list)], self.kinds["Text"])
        }
        fn unwrap(&mut self, out: u64) -> u64 {
            self.r
                .variant_payload(
                    out,
                    self.kinds["Outcome<Text,TextIssue>"],
                    0,
                    self.kinds["Text"],
                )
                .unwrap()
        }
    }
    #[test]
    fn small_heap_typed_projection_and_shared_sections() {
        let mut w = World::ready(32768);
        let t = w.kinds["Text"];
        let a = w.plain("Olá\n");
        let p = w.policy(0);
        assert!(w.r.start_record(t).is_err());
        for field in 0..4 {
            assert!(
                w.r.project_record(a, t, field, w.r.field_kind(t, field).unwrap())
                    .is_ok()
            );
        }
        let joined = w.compose(a, a, p).unwrap();
        let joined = w.unwrap(joined);
        assert_eq!(w.r.text_projection(joined, t).unwrap(), "Olá\n\n\nOlá\n");
        let list = w.r.rf(joined, t, 0).unwrap();
        let lk = w.r.field_kind(t, 0).unwrap();
        let blocks = w.r.list_values(list, lk).unwrap();
        let bk = w.r.list_shape(lk).unwrap().1;
        assert_eq!(w.r.text_payload(blocks[0], bk, 1, t).unwrap(), a);
        assert_eq!(w.r.text_payload(blocks[1], bk, 1, t).unwrap(), a);
    }

    #[test]
    fn joined_shares_complete_inputs_and_merges_only_piece_boundaries() {
        let mut w = World::ready(128 * 1024);
        let t = w.kinds["Text"];
        let a = w.plain("Olá");
        let b = w.plain("🌱");
        let empty = w.joined(&[]).unwrap();
        let pieces =
            w.r.build_list(w.kinds["List<Text>"], &[a, empty, b])
                .unwrap();
        let joined =
            w.r.collection(469, &[(pieces, w.kinds["List<Text>"])], t)
                .unwrap();
        assert_eq!(w.r.text_projection(joined, t).unwrap(), "Olá🌱");
        let blocks = w.kinds["List<TextBlock>"];
        let content = w.r.rf(joined, t, 0).unwrap();
        let block = w.r.list_values(content, blocks).unwrap()[0];
        assert_eq!(
            w.r.text_payload(block, w.kinds["TextBlock"], 2, w.kinds["List<Text>"])
                .unwrap(),
            pieces
        );
        let policy = w.policy(1);
        let separated = w.compose(a, b, policy).unwrap();
        let separated = w.unwrap(separated);
        let nested = w.joined(&[empty, separated, empty, joined, empty]).unwrap();
        assert_eq!(w.r.text_projection(nested, t).unwrap(), "Olá\n\n🌱Olá🌱");
        let strings = w.kinds["List<String>"];
        let result = w.r.collection(235, &[(nested, t)], strings).unwrap();
        let paragraphs =
            w.r.list_values(result, strings)
                .unwrap()
                .into_iter()
                .map(|value| w.r.get_string(value).unwrap().to_owned())
                .collect::<Vec<_>>();
        assert_eq!(paragraphs, ["Olá", "🌱Olá🌱"]);
        let outside = w.compose(nested, a, policy).unwrap();
        let outside = w.unwrap(outside);
        assert_eq!(
            w.r.text_projection(outside, t).unwrap(),
            "Olá\n\n🌱Olá🌱\n\nOlá"
        );
    }

    #[test]
    fn bulk_join_counts_logical_work_before_allocating_the_result() {
        let mut w = World::ready(32 * 1024 * 1024);
        let t = w.kinds["Text"];
        let a = w.plain("ação 🌱");
        let list = w.kinds["List<Text>"];
        for count in [10, 1_000, 10_000] {
            let pieces = w.r.build_list(list, &vec![a; count]).unwrap();
            let before = w.r.charged_bytes();
            let live = w.r.live_values();
            let started = std::time::Instant::now();
            let result = w.r.collection(469, &[(pieces, list)], t);
            if count < 10_000 {
                let joined = result.unwrap();
                assert_eq!(
                    w.r.text_projection(joined, t).unwrap(),
                    "ação 🌱".repeat(count)
                );
                assert!(
                    w.r.live_values() - live < 16,
                    "the input sequence remains shared"
                );
                eprintln!(
                    "join text: {count} pieces, passed, {:?}, managed bytes {}",
                    started.elapsed(),
                    w.r.charged_bytes() - before
                );
            } else {
                assert!(matches!(result, Err(RuntimeError::Limit(_))));
                assert_eq!(w.r.charged_bytes(), before);
                assert_eq!(w.r.live_values(), live);
                eprintln!(
                    "join text: {count} pieces, Text node limit, {:?}",
                    started.elapsed()
                );
            }
        }
        assert_eq!(w.r.text_projection(a, t).unwrap(), "ação 🌱");
    }
    #[test]
    fn joined_allocation_failure_rolls_back_and_preserves_inputs() {
        let mut w = World::ready(32768);
        let t = w.kinds["Text"];
        let a = w.plain("ação");
        let b = w.plain("🌱");
        let list = w.kinds["List<Text>"];
        let pieces = w.r.build_list(list, &[a, b]).unwrap();
        let bytes = w.r.charged_bytes();
        let live = w.r.live_values();
        for extra in [0, 64, 128, 256] {
            w.r.heap_budget = bytes + extra;
            assert!(matches!(
                w.r.collection(469, &[(pieces, list)], t),
                Err(RuntimeError::Limit(_))
            ));
            assert_eq!(w.r.charged_bytes(), bytes);
            assert_eq!(w.r.live_values(), live);
        }
        w.r.heap_budget = 32768;
        let limit = w.r.limits.values;
        w.r.limits.values = live + 3;
        assert!(matches!(
            w.r.collection(469, &[(pieces, list)], t),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(w.r.charged_bytes(), bytes);
        assert_eq!(w.r.live_values(), live);
        w.r.limits.values = limit;
        assert_eq!(w.r.text_projection(a, t).unwrap(), "ação");
        assert_eq!(w.r.text_projection(b, t).unwrap(), "🌱");
        let joined = w.r.collection(469, &[(pieces, list)], t).unwrap();
        assert_eq!(w.r.text_projection(joined, t).unwrap(), "ação🌱");
    }

    #[test]
    fn joined_document_cycles_are_bounded_before_result_allocation() {
        let mut w = World::ready(4 * 1024 * 1024);
        let t = w.kinds["Text"];
        let a = w.plain("x");
        let list = w.kinds["List<Text>"];
        let pieces = w.r.build_list(list, &[a]).unwrap();
        let joined = w.r.collection(469, &[(pieces, list)], t).unwrap();
        let link_kind = w.r.payload_kind(list, 1).unwrap();
        let link = w.r.text_payload(pieces, list, 1, link_kind).unwrap();
        let index = w.r.index(link).unwrap();
        let Some(ManagedValue::Record(record)) = w.r.slots[index].value.as_mut() else {
            panic!()
        };
        record.fields[0] = Some(joined);
        let before = w.r.charged_bytes();
        let live = w.r.live_values();
        assert!(matches!(
            w.r.text_projection(joined, t),
            Err(RuntimeError::Limit(_))
        ));
        assert!(matches!(
            w.r.collection(469, &[(pieces, list)], t),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(w.r.charged_bytes(), before);
        assert_eq!(w.r.live_values(), live);
        assert_eq!(w.r.text_projection(a, t).unwrap(), "x");
    }

    #[test]
    fn allocation_failure_rolls_back_and_preserves_inputs() {
        let mut w = World::ready(32768);
        let a = w.plain("a");
        let b = w.plain("b");
        let policy = w.policy(0);
        let bytes = w.r.charged_bytes();
        let live = w.r.live_values();
        for extra in [0, 64, 128, 256, 512] {
            w.r.heap_budget = bytes + extra;
            assert!(matches!(
                w.compose(a, b, policy),
                Err(RuntimeError::Limit(_))
            ));
            assert_eq!(w.r.charged_bytes(), bytes);
            assert_eq!(w.r.live_values(), live);
        }
        w.r.heap_budget = 32768;
        let limit = w.r.limits.values;
        w.r.limits.values = live + 3;
        assert!(matches!(
            w.compose(a, b, policy),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(w.r.live_values(), live);
        assert_eq!(w.r.charged_bytes(), bytes);
        w.r.limits.values = limit;
        assert_eq!(w.r.text_projection(a, w.kinds["Text"]).unwrap(), "a");
        assert_eq!(w.r.text_projection(b, w.kinds["Text"]).unwrap(), "b");
        assert!(w.compose(a, b, policy).is_ok());
    }
    #[test]
    fn logical_expansion_is_bounded_while_storage_stays_shared() {
        let mut w = World::ready(4 * 1024 * 1024);
        let t = w.kinds["Text"];
        let policy = w.policy(1);
        let original = w.plain("x");
        let mut value = original;
        let mut doubled = 0;
        loop {
            let before = w.r.charged_bytes();
            let live = w.r.live_values();
            let slots = w.r.slots.len();
            match w.compose(value, value, policy) {
                Ok(next) => {
                    value = w.unwrap(next);
                    doubled += 1;
                    assert!(doubled < 15);
                }
                Err(RuntimeError::Limit(_)) => {
                    assert_eq!(w.r.charged_bytes(), before);
                    assert_eq!(w.r.live_values(), live);
                    assert_eq!(
                        w.r.slots.len(),
                        slots,
                        "logical limits must be checked before managed allocation"
                    );
                    break;
                }
                Err(e) => panic!("{e:?}"),
            }
        }
        assert!(doubled >= 8);
        assert!(w.r.live_values() < 200);
        assert_eq!(w.r.text_projection(original, t).unwrap(), "x");
    }
    #[test]
    fn depth_output_and_metadata_byte_bounds_preserve_inputs() {
        let mut w = World::ready(16 * 1024 * 1024);
        let t = w.kinds["Text"];
        let policy = w.policy(1);
        let empty = w.plain("");
        let mut value = empty;
        let mut nesting = 0;
        while let Ok(next) = w.compose(value, empty, policy) {
            value = w.unwrap(next);
            nesting += 1;
            assert!(nesting < 128);
        }
        assert!(nesting > 40);
        assert_eq!(w.r.text_projection(empty, t).unwrap(), "");
        let large = w.plain(&"x".repeat(600_000));
        let before = w.r.charged_bytes();
        assert!(matches!(
            w.compose(large, large, policy),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(w.r.charged_bytes(), before);
        let s = w.r.allocate_string("x".repeat(MAX_BYTES - 2)).unwrap();
        assert!(matches!(
            w.r.collection(69, &[(s, 4)], t),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(w.r.get_string(s).unwrap().len(), MAX_BYTES - 2);
    }
    #[test]
    fn repeated_scope_renewal_keeps_only_live_text() {
        let mut w = World::ready(32768);
        let t = w.kinds["Text"];
        let outer = w.plain("outer");
        w.r.enter().unwrap();
        let mut state = w.plain("state");
        for _ in 0..300 {
            let next = w.plain("state");
            w.r.renew(next, t).unwrap();
            state = next;
            assert!(w.r.live_values() < 30);
            assert_eq!(w.r.text_projection(outer, t).unwrap(), "outer");
        }
        w.r.leave(state, t).unwrap();
        assert_eq!(w.r.text_projection(state, t).unwrap(), "state");
    }
    #[test]
    fn malformed_role_and_recursive_schema_reject_without_panicking() {
        for role in [0, 34, 33] {
            let mut w = World::new(32768);
            let t = w.kind("Text");
            w.r.metadata.remove(&t);
            w.r.type_role(t, role).unwrap();
            for c in "Text".chars() {
                w.r.type_label(t, c as u32).unwrap();
            }
            assert!(w.r.seal_schemas().is_err());
        }
        let mut w = World::new(32768);
        let t = w.kind("Text");
        let schema = w.r.schema_index(t).unwrap();
        w.r.schemas[schema].fields[0].kind = Some(t);
        assert!(w.r.seal_schemas().is_err());
    }
    #[test]
    fn paragraph_separators_have_an_independent_output_bound() {
        let mut w = World::ready(8 * 1024 * 1024);
        let t = w.kinds["Text"];
        let large = w.plain(&"x".repeat(MAX_BYTES - 3));
        let list = w.r.field_kind(t, 0).unwrap();
        let block = w.r.list_shape(list).unwrap().1;
        let inlines = w.r.payload_kind(block, 0).unwrap();
        let empty = w.r.build_list(inlines, &[]).unwrap();
        let empty = w.r.new_variant(block, 0, empty, inlines).unwrap();
        let content = w.r.rf(large, t, 0).unwrap();
        let mut walk = Walk::new(8 * 1024 * 1024);
        let mut cursor = content;
        let (paragraph, _) =
            w.r.text_list_next(&mut cursor, list, &mut walk)
                .unwrap()
                .unwrap();
        let content = w.r.build_list(list, &[paragraph, empty, empty]).unwrap();
        let args = [
            (content, list),
            (w.r.rf(large, t, 1).unwrap(), 4),
            (w.r.rf(large, t, 2).unwrap(), w.r.field_kind(t, 2).unwrap()),
            (w.r.rf(large, t, 3).unwrap(), w.r.field_kind(t, 3).unwrap()),
        ];
        let before = w.r.charged_bytes();
        assert!(matches!(
            w.r.collection(70, &args, w.kinds["Outcome<Text,TextIssue>"]),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "Text output",
                ..
            }))
        ));
        assert_eq!(w.r.charged_bytes(), before);
        assert_eq!(w.r.text_projection(large, t).unwrap().len(), MAX_BYTES - 3);
    }
    #[test]
    fn malformed_direct_value_cycles_are_bounded() {
        let mut w = World::ready(4 * 1024 * 1024);
        let t = w.kinds["Text"];
        let value = w.plain("x");
        let list = w.r.rf(value, t, 0).unwrap();
        let lk = w.r.field_kind(t, 0).unwrap();
        let link =
            w.r.text_payload(list, lk, 1, w.r.payload_kind(lk, 1).unwrap())
                .unwrap();
        let index = w.r.index(link).unwrap();
        let Some(ManagedValue::Record(record)) = w.r.slots[index].value.as_mut() else {
            panic!()
        };
        record.fields[1] = Some(list);
        assert!(matches!(
            w.r.text_projection(value, t),
            Err(RuntimeError::Limit(_))
        ));
    }
}
