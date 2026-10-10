//! CSV rows are ordinary immutable Lists and Strings (Design 122).
use super::csv_codec::{self as codec, Issue, Location};
use super::*;
impl Runtime {
    fn csv_temporary(&mut self, bytes: usize) -> Result<(), RuntimeError> {
        self.temporary(bytes, 1).map_err(|e| match e {
            RuntimeError::Limit(mut l) => {
                l.resource = "CSV scratch bytes";
                RuntimeError::Limit(l)
            }
            e => e,
        })
    }
    fn csv_vector<T>(&mut self, count: usize) -> Result<Vec<T>, RuntimeError> {
        let bytes = count
            .checked_mul(std::mem::size_of::<T>())
            .ok_or(RuntimeError::budget(
                "CSV scratch bytes",
                self.heap_budget as u64,
                None,
            ))?;
        self.csv_temporary(bytes)?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(count)
            .map_err(|_| RuntimeError::allocation("CSV scratch bytes", Some(bytes as u64)))?;
        Ok(values)
    }
    fn csv_items(&mut self, mut value: u64, kind: u32) -> Result<Vec<u64>, RuntimeError> {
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
        let mut values = self.csv_vector(count)?;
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
    fn csv_string_admission(&self, length: usize) -> Result<(), RuntimeError> {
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
    fn csv_failure(
        &mut self,
        out: u32,
        case: usize,
        location: Location,
    ) -> Result<u64, RuntimeError> {
        let reason = self.payload_kind(out, 1)?;
        let payload = self.payload_kind(reason, case)?;
        let payload = if case == 2 {
            self.string_new_index(payload, location.row)?
        } else {
            let at = self.string_new_index(self.field_kind(payload, 0)?, location.at)?;
            let row = self.string_new_index(self.field_kind(payload, 1)?, location.row)?;
            let column = self.string_new_index(self.field_kind(payload, 2)?, location.column)?;
            self.build_record(payload, &[at, row, column])?
        };
        let issue = self.tagged(reason, case, payload)?;
        self.tagged(out, 1, issue)
    }
    pub(super) fn csv_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::csv::validate_operation(self, code, &[args[0].1], out)
            .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        self.numeric_poll()?;
        match code {
            324 => {
                let maximum = self.budgets.collection_entries;
                let parsed = self.string_read(args[0].0, None, |input, _, m| {
                    codec::parse(input, maximum, m)
                })?;
                let parsed = match parsed {
                    Ok(v) => v,
                    Err(Issue::Unexpected(l)) => return self.csv_failure(out, 0, l),
                    Err(Issue::UnclosedQuote(l)) => return self.csv_failure(out, 1, l),
                };
                self.csv_temporary(parsed.storage())?;
                let list = self.payload_kind(out, 0)?;
                let (_, row_kind) = self.list_shape(list)?;
                let mut rows = self.csv_vector(parsed.rows.len())?;
                for range in &parsed.rows {
                    let entry = self.collection_temporary;
                    let mut fields = self.csv_vector(range.len())?;
                    for &f in &parsed.fields[range.clone()] {
                        self.csv_string_admission(f.bytes)?;
                        let text = self.string_read(args[0].0, None, |input, _, m| {
                            codec::field(input, f, m)
                        })?;
                        fields.push(self.allocate_string(text)?);
                    }
                    rows.push(self.build_list(row_kind, &fields)?);
                    drop(fields);
                    self.collection_temporary = entry;
                }
                let result = self.build_list(list, &rows)?;
                self.tagged(out, 0, result)
            }
            325 => self.csv_render(args[0], out),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    fn csv_render(&mut self, arg: (u64, u32), out: u32) -> Result<u64, RuntimeError> {
        let entry = self.collection_temporary;
        let rows = self.csv_items(arg.0, arg.1)?;
        let (_, row_kind) = self.list_shape(arg.1)?;
        let mut total = 0usize;
        // Retain only handles and quoting decisions while sizing the whole output.
        let mut plans = self.csv_vector(rows.len())?;
        for (index, &row) in rows.iter().enumerate() {
            let fields = self.csv_items(row, row_kind)?;
            if fields.is_empty() {
                drop(fields);
                drop(plans);
                drop(rows);
                self.collection_temporary = entry;
                return self.csv_failure(
                    out,
                    2,
                    Location {
                        at: 0,
                        row: index,
                        column: 0,
                    },
                );
            }
            let mut quoting = self.csv_vector(fields.len())?;
            total = total
                .checked_add(fields.len())
                .and_then(|n| n.checked_add(1))
                .ok_or(RuntimeError::budget(
                    "String bytes",
                    self.budgets.string_bytes as u64,
                    None,
                ))?; // commas and CRLF
            for &field in &fields {
                let q = self.string_read(field, None, |text, _, m| {
                    super::protocol_codec::size(total, m)?;
                    let q = codec::quoted(text, m)?;
                    total = codec::rendered_length(text, q, total, m)?;
                    Ok(q)
                })?;
                quoting.push(q);
            }
            plans.push((fields, quoting));
        }
        self.csv_string_admission(total)?;
        self.csv_temporary(total)?;
        let mut text = String::new();
        text.try_reserve_exact(total)
            .map_err(|_| RuntimeError::allocation("CSV scratch bytes", Some(total as u64)))?;
        for (fields, quoting) in &plans {
            for (i, (&field, &q)) in fields.iter().zip(quoting).enumerate() {
                if i != 0 {
                    self.tick()?;
                    text.push(',');
                }
                self.string_read(field, None, |s, _, m| {
                    codec::render_field(s, q, &mut text, m)
                })?;
            }
            self.codec_work(2)?;
            text.push_str("\r\n");
        }
        if text.len() != total {
            return Err(RuntimeError::InvalidKind);
        }
        self.collection_temporary -= text.capacity();
        let value = self.allocate_string(text)?;
        self.tagged(out, 0, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standard_test_schema::Schemas;
    fn fixture() -> (Runtime, Schemas) {
        let mut r = Runtime::default();
        let mut s = Schemas::new();
        s.add(&mut r, "Outcome<List<List<String>>,Rava.Csv.CsvIssue>");
        s.add(&mut r, "Outcome<String,Rava.Csv.CsvIssue>");
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        (r, s)
    }
    fn rows(r: &mut Runtime, s: &Schemas, rows: &[&[&str]]) -> u64 {
        let mut out = Vec::new();
        for row in rows {
            let mut values = Vec::new();
            for v in *row {
                values.push(r.allocate_string((*v).into()).unwrap());
            }
            out.push(r.build_list(s.ids["List<String>"], &values).unwrap());
        }
        r.build_list(s.ids["List<List<String>>"], &out).unwrap()
    }
    #[test]
    fn csv_complete_output_bound_and_empty_row_precedence() {
        for maximum in [6, 7] {
            let (mut r, s) = fixture();
            let input = rows(&mut r, &s, &[&["", ""]]);
            r.budgets.string_bytes = maximum;
            r.budgets.collection_entries = 2;
            let result = r.collection(
                325,
                &[(input, s.ids["List<List<String>>"])],
                s.ids["Outcome<String,Rava.Csv.CsvIssue>"],
            );
            if maximum == 7 {
                let out = s.ids["Outcome<String,Rava.Csv.CsvIssue>"];
                let v = r.variant(result.unwrap(), out).unwrap().payload.unwrap();
                assert_eq!(r.get_string(v).unwrap(), "\"\",\"\"\r\n");
            } else {
                assert!(matches!(
                    result,
                    Err(RuntimeError::Limit(ResourceLimit {
                        resource: "String bytes",
                        ..
                    }))
                ));
            }
        }
        let (mut r, s) = fixture();
        let input = rows(&mut r, &s, &[&["", ""], &[]]);
        r.budgets.string_bytes = 6;
        assert!(matches!(
            r.collection(
                325,
                &[(input, s.ids["List<List<String>>"])],
                s.ids["Outcome<String,Rava.Csv.CsvIssue>"]
            ),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "String bytes",
                ..
            }))
        ));
    }
    #[test]
    fn csv_late_failure_rolls_back_all_published_cells() {
        let (mut r, s) = fixture();
        let text = r.allocate_string("a,b\nc,d".into()).unwrap();
        let live = r.live;
        let bytes = r.charged_bytes;
        r.collection_temporary = 37;
        r.limits.values = live + 3;
        assert!(matches!(
            r.collection(
                324,
                &[(text, 4)],
                s.ids["Outcome<List<List<String>>,Rava.Csv.CsvIssue>"]
            ),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(
            (r.live, r.charged_bytes, r.collection_temporary),
            (live, bytes, 37)
        );
        assert_eq!(r.get_string(text).unwrap(), "a,b\nc,d");
    }
    #[test]
    fn csv_collection_limit_applies_to_each_list_and_empty_rows_return_typed_failure() {
        let (mut r, s) = fixture();
        let input = rows(&mut r, &s, &[&["", ""], &["", ""]]);
        r.budgets.collection_entries = 2;
        let out = s.ids["Outcome<String,Rava.Csv.CsvIssue>"];
        let value = r
            .collection(325, &[(input, s.ids["List<List<String>>"])], out)
            .unwrap();
        assert_eq!(r.variant(value, out).unwrap().case, 0);
        let input = rows(&mut r, &s, &[&[]]);
        r.collection_temporary = 37;
        let value = r
            .collection(325, &[(input, s.ids["List<List<String>>"])], out)
            .unwrap();
        assert_eq!(r.variant(value, out).unwrap().case, 1);
        assert_eq!(r.collection_temporary, 37);
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    use crate::standard_test_schema::Schemas;
    fn fixture() -> (Runtime, Schemas) {
        let mut r = Runtime::default();
        let mut s = Schemas::new();
        s.add(&mut r, "Outcome<List<List<String>>,Rava.Csv.CsvIssue>");
        s.add(&mut r, "Outcome<String,Rava.Csv.CsvIssue>");
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        (r, s)
    }
    #[test]
    fn csv_nine_handles_use_one_exact_reservation() {
        for available in [71, 72] {
            let (mut r, s) = fixture();
            let text = r.allocate_string("".into()).unwrap();
            let list = r.build_list(s.ids["List<String>"], &[text; 9]).unwrap();
            let live = r.live;
            let bytes = r.charged_bytes;
            r.collection_temporary = 0;
            r.heap_budget = bytes + available;
            let result = r.csv_items(list, s.ids["List<String>"]);
            if available == 72 {
                let result = result.unwrap();
                assert_eq!(
                    (result.len(), result.capacity(), r.collection_temporary),
                    (9, 9, 72)
                );
            } else {
                assert!(matches!(
                    result,
                    Err(RuntimeError::Limit(ResourceLimit {
                        resource: "CSV scratch bytes",
                        ..
                    }))
                ));
                assert_eq!(r.collection_temporary, 0);
            }
            assert_eq!((r.live, r.charged_bytes), (live, bytes));
        }
    }
    #[test]
    fn csv_managed_admission_precedes_field_copy_with_competing_steps() {
        let input = "a".repeat(128);
        let mut steps = 0;
        let mut m = crate::string_unicode::Meter {
            steps: &mut steps,
            maximum_steps: None,
            available: usize::MAX,
            scratch: 0,
            string_bytes: usize::MAX,
            cancellation: None,
        };
        let parsed = codec::parse(&input, 10, &mut m).unwrap().unwrap();
        let scratch = parsed.storage() + 16;
        drop(parsed);
        for maximum in [steps - 1, steps] {
            let (mut r, s) = fixture();
            let text = r.allocate_string(input.clone()).unwrap();
            let bytes = r.charged_bytes;
            let live = r.live;
            r.collection_temporary = 37;
            r.heap_budget = bytes + scratch + 128 + 256 - 1;
            r.steps = 0;
            r.limits.steps = Some(maximum);
            let result = r.collection(
                324,
                &[(text, 4)],
                s.ids["Outcome<List<List<String>>,Rava.Csv.CsvIssue>"],
            );
            let expected = if maximum == steps {
                "managed value bytes"
            } else {
                "execution step"
            };
            assert!(
                matches!(result,Err(RuntimeError::Limit(ResourceLimit{resource,..})) if resource==expected),
                "{result:?}"
            );
            assert_eq!(
                (r.live, r.charged_bytes, r.collection_temporary),
                (live, bytes, 37)
            );
            assert_eq!(r.get_string(text).unwrap(), input);
        }
    }
    #[test]
    fn csv_render_managed_admission_precedes_emission() {
        let (mut r, s) = fixture();
        let text = r.allocate_string("a".repeat(128)).unwrap();
        let row = r.build_list(s.ids["List<String>"], &[text]).unwrap();
        let rows = r.build_list(s.ids["List<List<String>>"], &[row]).unwrap();
        // Two exact list scans: each consumes 2 outer visits + 1 head projection,
        // then 128 quoting bytes and 128 sizing bytes, with no emission yet.
        r.steps = 0;
        let outer = r.csv_items(rows, s.ids["List<List<String>>"]).unwrap();
        let inner = r.csv_items(row, s.ids["List<String>"]).unwrap();
        let before = r.steps;
        drop((outer, inner));
        r.collection_temporary = 0;
        let expected_steps = before + 256;
        let scratch = 8 + 8 + 1 + std::mem::size_of::<(Vec<u64>, Vec<bool>)>();
        let bytes = r.charged_bytes;
        let live = r.live;
        r.heap_budget = bytes + scratch + 128 + 2 * 130 - 1;
        r.steps = 0;
        r.limits.steps = Some(expected_steps);
        r.collection_temporary = 37;
        let result = r.collection(
            325,
            &[(rows, s.ids["List<List<String>>"])],
            s.ids["Outcome<String,Rava.Csv.CsvIssue>"],
        );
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
        assert_eq!(r.steps, expected_steps);
        assert_eq!(
            (r.live, r.charged_bytes, r.collection_temporary),
            (live, bytes, 37)
        );
    }
}
