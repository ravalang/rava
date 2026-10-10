//! Checked TOML trees and codec publication (Design 123).
use super::string_unicode::Meter;
use super::toml_codec::{self as codec, Issue, Node, Step};
use super::*;
use num_traits::ToPrimitive;
impl Runtime {
    fn toml_temporary(&mut self, bytes: usize) -> Result<(), RuntimeError> {
        self.temporary(bytes, 1).map_err(|e| match e {
            RuntimeError::Limit(mut l) => {
                l.resource = "TOML scratch bytes";
                RuntimeError::Limit(l)
            }
            e => e,
        })
    }
    fn toml_vector<T>(&mut self, count: usize) -> Result<Vec<T>, RuntimeError> {
        let bytes = count
            .checked_mul(std::mem::size_of::<T>())
            .ok_or(RuntimeError::budget(
                "TOML scratch bytes",
                self.heap_budget as u64,
                None,
            ))?;
        self.toml_temporary(bytes)?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(count)
            .map_err(|_| RuntimeError::allocation("TOML scratch bytes", Some(bytes as u64)))?;
        Ok(values)
    }
    fn toml_items(&mut self, mut value: u64, kind: u32) -> Result<Vec<u64>, RuntimeError> {
        let first = value;
        let (link, element) = self.list_shape(kind)?;
        let mut count = 0;
        loop {
            self.tick()?;
            let node = self.variant(value, kind)?;
            if node.case == 0 {
                break;
            }
            count += 1;
            if count > self.budgets.collection_entries {
                return Err(RuntimeError::budget(
                    "collection entries",
                    self.budgets.collection_entries as u64,
                    Some(count as u64),
                ));
            }
            value = self.rf(node.payload.ok_or(RuntimeError::InvalidKind)?, link, 1)?;
        }
        let mut values = self.toml_vector(count)?;
        value = first;
        for _ in 0..count {
            self.tick()?;
            let node = self
                .variant(value, kind)?
                .payload
                .ok_or(RuntimeError::InvalidKind)?;
            values.push(self.project_record(node, link, 0, element)?);
            value = self.rf(node, link, 1)?;
        }
        Ok(values)
    }
    fn toml_string_admission(&self, length: usize) -> Result<(), RuntimeError> {
        if self.live >= self.limits.values {
            return Err(RuntimeError::budget(
                "live managed values",
                self.limits.values as u64,
                self.live.checked_add(1).map(|n| n as u64),
            ));
        }
        let charge = length
            .checked_mul(2)
            .and_then(|n| n.checked_add(128))
            .ok_or(RuntimeError::budget(
                "managed value bytes",
                self.heap_budget as u64,
                None,
            ))?;
        self.revised_charge(0, charge)?;
        Ok(())
    }
    fn toml_meter<T>(
        &mut self,
        f: impl FnOnce(&mut Meter<'_>) -> Result<T, RuntimeError>,
    ) -> Result<T, RuntimeError> {
        let cancellation = self.task_cancellation();
        let mut m = Meter {
            steps: &mut self.steps,
            maximum_steps: self.limits.steps,
            available: self
                .heap_budget
                .saturating_sub(self.charged_bytes)
                .saturating_sub(self.collection_temporary),
            scratch: 0,
            string_bytes: self.budgets.string_bytes,
            cancellation: Some(&cancellation),
        };
        f(&mut m)
    }
    fn toml_failure(&mut self, out: u32, issue: Issue) -> Result<u64, RuntimeError> {
        let storage = self.toml_meter(|m| issue.storage(m))?;
        self.toml_temporary(storage)?;
        let kind = self.payload_kind(out, 1)?;
        let (case, payload) = match issue {
            Issue::Syntax(at) => {
                let payload = self.string_new_index(self.payload_kind(kind, 0)?, at)?;
                (0, payload)
            }
            Issue::Invalid(path, reason) => {
                let problem = self.payload_kind(kind, 1)?;
                let list = self.field_kind(problem, 0)?;
                let (_, segment) = self.list_shape(list)?;
                let mut values = self.toml_vector(path.len())?;
                for step in path {
                    let (case, payload) = match step {
                        Step::Field(key) => {
                            self.toml_string_admission(key.len())?;
                            (0, self.allocate_string(key)?)
                        }
                        Step::Element(i) => {
                            (1, self.string_new_index(self.payload_kind(segment, 1)?, i)?)
                        }
                    };
                    values.push(self.tagged(segment, case, payload)?);
                }
                let path = self.build_list(list, &values)?;
                let reason = self.tagged(self.field_kind(problem, 1)?, reason, 0)?;
                (1, self.build_record(problem, &[path, reason])?)
            }
        };
        let issue = self.tagged(kind, case, payload)?;
        self.tagged(out, 1, issue)
    }
    pub(super) fn toml_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::toml::validate_operation(self, code, &[args[0].1], out)
            .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        self.numeric_poll()?;
        let entry = self.collection_temporary;
        if code == 326 {
            let maximum = self.budgets.collection_entries;
            let node =
                match self.string_read(args[0].0, None, |s, _, m| codec::parse(s, maximum, m))? {
                    Ok(n) => n,
                    Err(e) => return self.toml_failure(out, e),
                };
            let storage = self.toml_meter(|m| node.storage(m))?;
            self.toml_temporary(storage)?;
            let document = self.payload_kind(out, 0)?;
            let table = self.field_kind(document, 0)?;
            let Node::Table(fields) = node else {
                return Err(RuntimeError::InvalidKind);
            };
            let fields = self.toml_publish_table(fields, table)?;
            let value = self.build_record(document, &[fields])?;
            self.tagged(out, 0, value)
        } else {
            let dictionary = self.field_kind(args[0].1, 0)?;
            let fields = self.project_record(args[0].0, args[0].1, 0, dictionary)?;
            let mut count = 0;
            let node = self.toml_read_table(fields, dictionary, 1, &mut count)?;
            if let Some(issue) = self.toml_meter(|m| codec::validate(&node, m))? {
                drop(node);
                self.collection_temporary = entry;
                return self.toml_failure(out, issue);
            }
            let length = self.toml_meter(|m| codec::size(&node, m))?;
            self.toml_string_admission(length)?;
            let text = self.toml_meter(|m| codec::render(&node, length, m))?;
            drop(node);
            self.collection_temporary = entry;
            let text = self.allocate_string(text)?;
            self.tagged(out, 0, text)
        }
    }
    fn toml_read_bound(
        &mut self,
        depth: usize,
        container: bool,
        count: &mut usize,
    ) -> Result<(), RuntimeError> {
        self.toml_meter(|m| codec::visit(depth, container, count, m))
    }
    fn toml_read_table(
        &mut self,
        value: u64,
        kind: u32,
        depth: usize,
        count: &mut usize,
    ) -> Result<Node, RuntimeError> {
        self.toml_read_bound(depth, true, count)?;
        let (list, list_kind) = self.carrier_list(value, kind)?;
        let (_, pair) = self.list_shape(list_kind)?;
        let node = self.field_kind(pair, 1)?;
        let entries = self.toml_items(list, list_kind)?;
        let mut fields = self.toml_vector(entries.len())?;
        for entry in &entries {
            let key = self.project_record(*entry, pair, 0, 4)?;
            let key = self.string_read(key, None, |s, _, m| codec::text(s, m))?;
            self.toml_temporary(key.capacity())?;
            let child = self.project_record(*entry, pair, 1, node)?;
            let child = self.toml_read_value(child, node, depth + 1, count)?;
            fields.push((key, child));
        }
        self.toml_meter(|m| codec::sort(&mut fields, m))?;
        self.collection_temporary -= entries.capacity() * std::mem::size_of::<u64>();
        drop(entries);
        Ok(Node::Table(fields))
    }
    fn toml_read_value(
        &mut self,
        value: u64,
        kind: u32,
        depth: usize,
        count: &mut usize,
    ) -> Result<Node, RuntimeError> {
        let v = self.variant(value, kind)?;
        let case = v.case;
        let payload = v.payload.ok_or(RuntimeError::InvalidKind)?;
        let ty = self.payload_kind(kind, case)?;
        if case == 6 {
            return self.toml_read_table(payload, ty, depth, count);
        }
        self.toml_read_bound(depth, case == 5, count)?;
        Ok(match case {
            0 => {
                let s = self.string_read(payload, None, |s, _, m| codec::text(s, m))?;
                self.toml_temporary(s.capacity())?;
                Node::String(s)
            }
            1 => Node::Integer(self.get(payload)?.to_i64()),
            2 => Node::Float(super::mathematics::canonical_float(
                self.float(payload, ty)?,
            )),
            3 => Node::Bool(payload != 0),
            4 => {
                let v = self.variant(payload, ty)?;
                let tag = v.case;
                let text = v.payload.ok_or(RuntimeError::InvalidKind)?;
                self.string_read(text, None, |s, _, m| codec::temporal(tag, s, m))?
            }
            5 => {
                let handles = self.toml_items(payload, ty)?;
                let mut nodes = self.toml_vector(handles.len())?;
                for handle in &handles {
                    nodes.push(self.toml_read_value(*handle, kind, depth + 1, count)?);
                }
                self.collection_temporary -= handles.capacity() * std::mem::size_of::<u64>();
                drop(handles);
                Node::Array(nodes)
            }
            _ => return Err(RuntimeError::InvalidKind),
        })
    }
    fn toml_publish_table(
        &mut self,
        fields: Vec<(String, Node)>,
        kind: u32,
    ) -> Result<u64, RuntimeError> {
        let list = self.field_kind(kind, 0)?;
        let (_, pair) = self.list_shape(list)?;
        let node = self.field_kind(pair, 1)?;
        let mark = self.collection_temporary;
        let mut values = self.toml_vector(fields.len())?;
        for (key, child) in fields {
            self.toml_string_admission(key.len())?;
            let key = self.allocate_string(key)?;
            let child = self.toml_publish(child, node)?;
            values.push(self.build_record(pair, &[key, child])?);
        }
        let list = self.build_list(list, &values)?;
        drop(values);
        self.collection_temporary = mark;
        self.build_record(kind, &[list])
    }
    fn toml_publish(&mut self, node: Node, kind: u32) -> Result<u64, RuntimeError> {
        let (case, payload) = match node {
            Node::String(s) => {
                self.toml_string_admission(s.len())?;
                (0, self.allocate_string(s)?)
            }
            Node::Integer(Some(i)) => (1, self.allocate(BigInt::from(i))?),
            Node::Float(f) => (2, self.wrapped_float(self.payload_kind(kind, 2)?, f)?),
            Node::Bool(b) => (3, u64::from(b)),
            Node::Temporal(case, d, unknown) => {
                let temporal = self.payload_kind(kind, 4)?;
                self.toml_string_admission(codec::temporal_length(d, unknown)?)?;
                let s = self.toml_meter(|m| codec::temporal_text(d, unknown, m))?;
                let s = self.allocate_string(s)?;
                (4, self.tagged(temporal, case, s)?)
            }
            Node::Array(children) => {
                let list = self.payload_kind(kind, 5)?;
                let mark = self.collection_temporary;
                let mut values = self.toml_vector(children.len())?;
                for child in children {
                    values.push(self.toml_publish(child, kind)?);
                }
                let result = self.build_list(list, &values)?;
                drop(values);
                self.collection_temporary = mark;
                (5, result)
            }
            Node::Table(fields) => (
                6,
                self.toml_publish_table(fields, self.payload_kind(kind, 6)?)?,
            ),
            _ => return Err(RuntimeError::InvalidKind),
        };
        self.tagged(kind, case, payload)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::standard_test_schema::Schemas;
    fn fixture() -> (Runtime, Schemas) {
        let mut r = Runtime::default();
        let mut s = Schemas::new();
        s.add(
            &mut r,
            "Outcome<Rava.Toml.TomlDocument,Rava.Toml.TomlIssue>",
        );
        s.add(&mut r, "Outcome<String,Rava.Toml.TomlIssue>");
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        (r, s)
    }
    fn parse(r: &mut Runtime, s: &Schemas, text: &str) -> u64 {
        let input = r.allocate_string(text.into()).unwrap();
        let out = s.ids["Outcome<Rava.Toml.TomlDocument,Rava.Toml.TomlIssue>"];
        let value = r.collection(326, &[(input, 4)], out).unwrap();
        let v = r.variant(value, out).unwrap();
        assert_eq!(v.case, 0);
        v.payload.unwrap()
    }
    #[test]
    fn toml_managed_roundtrip_covers_scalar_and_recursive_values() {
        let (mut r, s) = fixture();
        let doc = parse(&mut r, &s, "a=[1,{x=2.5}]\nb=1979-05-27T07:32:00-00:00\n");
        let out = s.ids["Outcome<String,Rava.Toml.TomlIssue>"];
        let value = r
            .collection(327, &[(doc, s.ids["Rava.Toml.TomlDocument"])], out)
            .unwrap();
        let v = r.variant(value, out).unwrap();
        assert_eq!(v.case, 0);
        assert_eq!(
            r.get_string(v.payload.unwrap()).unwrap(),
            "\"a\" = [1, {\"x\" = 2.5}]\n\"b\" = 1979-05-27T07:32:00-00:00\n"
        );
    }
    #[test]
    fn toml_late_managed_failure_rolls_back_every_published_value() {
        let source = "x=[1,2,3,{a=\"last\"}]";
        let total = {
            let (mut r, s) = fixture();
            parse(&mut r, &s, source);
            r.steps
        };
        let (mut r, s) = fixture();
        let input = r.allocate_string(source.into()).unwrap();
        let before = (r.live, r.charged_bytes);
        r.collection_temporary = 37;
        r.limits.steps = Some(total - 1);
        let result = r.collection(
            326,
            &[(input, 4)],
            s.ids["Outcome<Rava.Toml.TomlDocument,Rava.Toml.TomlIssue>"],
        );
        assert!(matches!(result, Err(RuntimeError::Limit(_))));
        assert_eq!((r.live, r.charged_bytes), before);
        assert_eq!(r.collection_temporary, 37);
        assert_eq!(r.get_string(input).unwrap(), source);
    }
    #[test]
    fn toml_render_managed_admission_precedes_output_emission() {
        let (mut r, s) = fixture();
        let doc = parse(&mut r, &s, "x=\"abcdefghijklmnopqrstuvwxyz\"");
        let kind = s.ids["Rava.Toml.TomlDocument"];
        let out = s.ids["Outcome<String,Rava.Toml.TomlIssue>"];
        let before = (r.live, r.charged_bytes);
        let start = r.steps;
        let dk = r.field_kind(kind, 0).unwrap();
        let d = r.project_record(doc, kind, 0, dk).unwrap();
        let mut count = 0;
        let node = r.toml_read_table(d, dk, 1, &mut count).unwrap();
        assert!(
            r.toml_meter(|m| codec::validate(&node, m))
                .unwrap()
                .is_none()
        );
        let len = r.toml_meter(|m| codec::size(&node, m)).unwrap();
        let sizing_steps = r.steps;
        let heap = r.charged_bytes + r.collection_temporary + 128 + 2 * len - 1;
        drop(node);
        r.steps = start;
        r.collection_temporary = 37;
        r.heap_budget = heap;
        r.limits.steps = Some(sizing_steps);
        let result = r.collection(327, &[(doc, kind)], out);
        assert!(
            matches!(
                result,
                Err(RuntimeError::Limit(ResourceLimit {
                    resource: "managed value bytes",
                    ..
                }))
            ),
            "{result:?}"
        );
        assert_eq!((r.live, r.charged_bytes), before);
        assert_eq!(r.collection_temporary, 37);
    }
    #[test]
    fn toml_publication_at_depth128_fits_the_normal_thread_stack() {
        let (mut r, s) = fixture();
        let wire = format!("x={}0{}", "[".repeat(127), "]".repeat(127));
        let doc = parse(&mut r, &s, &wire);
        let out = s.ids["Outcome<String,Rava.Toml.TomlIssue>"];
        let value = r
            .collection(327, &[(doc, s.ids["Rava.Toml.TomlDocument"])], out)
            .unwrap();
        let v = r.variant(value, out).unwrap();
        assert_eq!(v.case, 0);
        assert_eq!(
            r.get_string(v.payload.unwrap()).unwrap(),
            format!("\"x\" = {}0{}\n", "[".repeat(127), "]".repeat(127))
        );
    }
}
