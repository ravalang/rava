//! Validation and comparison of ordinary, caller-constructed directory snapshots.
use super::*;
use rava_host::files::{Budget, Failure, Issue};
#[derive(Debug)]
struct Row {
    path: Vec<Vec<u8>>,
    kind: usize,
    size: BigInt,
    modified: Option<BigInt>,
}
fn compare(a: &Row, z: &Row, b: &mut Budget<'_>) -> rava_host::files::Result<std::cmp::Ordering> {
    for (a, z) in a.path.iter().zip(&z.path) {
        let order = b.compare(a, z)?;
        if !order.is_eq() {
            return Ok(order);
        }
    }
    b.visit(1)?;
    Ok(a.path.len().cmp(&z.path.len()))
}
impl Runtime {
    fn files_list(&mut self, first: u64, kind: u32) -> Result<Vec<u64>, RuntimeError> {
        let (link, element) = self.list_shape(kind)?;
        let mut value = first;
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
        let mut values = self.vector(count)?;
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
    fn files_snapshot_name(
        &mut self,
        value: u64,
        kind: u32,
    ) -> Result<Option<Vec<u8>>, RuntimeError> {
        let variant = self.variant(value, kind)?;
        let case = variant.case;
        let value = variant.payload.ok_or(RuntimeError::InvalidKind)?;
        let bytes = match case {
            0 => {
                let data = self.get_string(value)?;
                if !rava_host::files::name(data.as_bytes()) {
                    return Ok(None);
                }
                let n = data.len();
                self.codec_work(n)?;
                self.temporary(n, 1)?;
                self.get_string(value)?.as_bytes().to_vec()
            }
            1 => {
                let data = self
                    .byte_buffers
                    .get(&value)
                    .ok_or(RuntimeError::InvalidHandle)?;
                if !rava_host::files::name(data) {
                    return Ok(None);
                }
                self.byte_data(value, self.payload_kind(kind, 1)?)?
            }
            _ => return Err(RuntimeError::InvalidKind),
        };
        Ok(Some(bytes))
    }
    fn files_snapshot_number(&mut self, value: u64, kind: u32) -> Result<BigInt, RuntimeError> {
        let v = self.rf(value, kind, 0)?;
        let bytes = self
            .get(v)?
            .bits()
            .div_ceil(8)
            .try_into()
            .map_err(|_| RuntimeError::InvalidKind)?;
        self.codec_work(bytes)?;
        self.temporary(bytes, 1)?;
        Ok(self.get(v)?.clone())
    }
    fn files_snapshot_rows(
        &mut self,
        value: u64,
        kind: u32,
    ) -> Result<Option<Vec<Row>>, RuntimeError> {
        let list = self.field_kind(kind, 0)?;
        let element = self.list_shape(list)?.1;
        let entries = self.files_list(self.rf(value, kind, 0)?, list)?;
        let mut result = self.vector(entries.len())?;
        for entry in entries {
            self.tick()?;
            let parent_kind = self.field_kind(element, 0)?;
            let parents = self.files_list(self.rf(entry, element, 0)?, parent_kind)?;
            if parents.len() >= 128 {
                return Err(RuntimeError::budget(
                    "filesystem snapshot depth",
                    128,
                    Some(parents.len() as u64 + 1),
                ));
            }
            let mut path = self.vector(parents.len() + 1)?;
            let name_kind = self.list_shape(parent_kind)?.1;
            for part in parents {
                let Some(part) = self.files_snapshot_name(part, name_kind)? else {
                    return Ok(None);
                };
                path.push(part);
            }
            let Some(name) = self
                .files_snapshot_name(self.rf(entry, element, 1)?, self.field_kind(element, 1)?)?
            else {
                return Ok(None);
            };
            path.push(name);
            let kind = self
                .variant(self.rf(entry, element, 2)?, self.field_kind(element, 2)?)?
                .case;
            let size = self
                .files_snapshot_number(self.rf(entry, element, 3)?, self.field_kind(element, 3)?)?;
            let modified_kind = self.field_kind(element, 4)?;
            let modified = self.variant(self.rf(entry, element, 4)?, modified_kind)?;
            let modified = if modified.case == 1 {
                None
            } else {
                let value = modified.payload.ok_or(RuntimeError::InvalidKind)?;
                Some(self.files_snapshot_number(value, self.payload_kind(modified_kind, 0)?)?)
            };
            result.push(Row {
                path,
                kind,
                size,
                modified,
            });
        }
        Ok(Some(result))
    }
    pub(super) fn files_snapshot_changes(
        &mut self,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let Some(mut a) = self.files_snapshot_rows(args[0].0, args[0].1)? else {
            return self.files_failure(out, Issue::InvalidSnapshot);
        };
        let Some(mut z) = self.files_snapshot_rows(args[1].0, args[1].1)? else {
            return self.files_failure(out, Issue::InvalidSnapshot);
        };
        let maximum = a
            .len()
            .checked_add(z.len())
            .ok_or(RuntimeError::InvalidKind)?;
        let mut changes = self.vector(maximum)?;
        let result = self.files_call(4096, |_, b| {
            b.sort(&mut a, compare)?;
            b.sort(&mut z, compare)?;
            for rows in [&a, &z] {
                for pair in rows.windows(2) {
                    if compare(&pair[0], &pair[1], b)?.is_eq() {
                        return Err(Failure::Domain(Issue::InvalidSnapshot));
                    }
                }
            }
            let (mut ai, mut zi) = (0, 0);
            while ai < a.len() || zi < z.len() {
                b.visit(1)?;
                let order = match (a.get(ai), z.get(zi)) {
                    (Some(a), Some(z)) => compare(a, z, b)?,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, None) => break,
                };
                match order {
                    std::cmp::Ordering::Less => {
                        changes.push((false, ai, 1usize));
                        ai += 1;
                    }
                    std::cmp::Ordering::Greater => {
                        changes.push((true, zi, 0usize));
                        zi += 1;
                    }
                    std::cmp::Ordering::Equal => {
                        let (left, right) = (&a[ai], &z[zi]);
                        let mut bits = left.size.bits().saturating_add(right.size.bits());
                        bits = bits
                            .saturating_add(left.modified.as_ref().map_or(0, BigInt::bits))
                            .saturating_add(right.modified.as_ref().map_or(0, BigInt::bits));
                        b.visit(bits.div_ceil(8).try_into().map_err(|_| Failure::Steps)?)?;
                        if left.kind != right.kind
                            || left.size != right.size
                            || left.modified != right.modified
                        {
                            changes.push((true, zi, 2usize));
                        }
                        ai += 1;
                        zi += 1;
                    }
                }
            }
            Ok(())
        })?;
        if let Err(issue) = result {
            return self.files_failure(out, issue);
        }
        if changes.len() > self.budgets.collection_entries {
            return Err(RuntimeError::budget(
                "collection entries",
                self.budgets.collection_entries as u64,
                Some(changes.len() as u64),
            ));
        }
        let list = self.payload_kind(out, 0)?;
        let kind = self.list_shape(list)?.1;
        let mut values = self.vector(changes.len())?;
        for (right, index, change) in changes {
            self.tick()?;
            let row = if right { &z[index] } else { &a[index] };
            let tag = self.tagged(self.field_kind(kind, 0)?, change, 0)?;
            let parent =
                self.files_parents(self.field_kind(kind, 1)?, &row.path[..row.path.len() - 1])?;
            let name = self.files_name(self.field_kind(kind, 2)?, row.path.last().unwrap())?;
            values.push(self.build_record(kind, &[tag, parent, name])?);
        }
        let value = self.build_list(list, &values)?;
        self.tagged(out, 0, value)
    }
}
