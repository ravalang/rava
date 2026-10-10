use super::*;

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Value {
    Directory(RootIdentity),
    Link(EntryObservation, [u8; 32]),
    Absent(RootIdentity),
}
#[derive(Debug)]
pub(super) struct Observation {
    root: usize,
    path: String,
    value: Value,
    seen: bool,
}
#[derive(Debug, Default)]
pub(super) struct Store {
    pub rows: Vec<Observation>,
    frozen: bool,
}
impl Store {
    pub fn begin(&mut self) {
        for row in &mut self.rows {
            row.seen = false;
        }
    }
    pub fn finish(&mut self) -> Result<(), LoadError> {
        if self.rows.iter().any(|row| !row.seen) {
            return Err(LoadError::Changed);
        }
        self.frozen = true;
        Ok(())
    }
    pub fn record(
        &mut self,
        root: usize,
        path: &str,
        value: Value,
        ledger: &mut Ledger,
        work: &mut Work,
    ) -> Result<(), LoadError> {
        let mut low = 0;
        let mut high = self.rows.len();
        while low < high {
            let mid = low + (high - low) / 2;
            let row = &self.rows[mid];
            work.charge(row.path.len() + path.len() + 1)?;
            match (row.root, row.path.as_str()).cmp(&(root, path)) {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => {
                    if row.value != value {
                        return Err(LoadError::Changed);
                    }
                    self.rows[mid].seen = true;
                    return Ok(());
                }
            }
        }
        if self.frozen {
            return Err(LoadError::Changed);
        }
        check_limit(
            "native namespace observation count",
            MAX_OBSERVATIONS,
            self.rows.len() + 1,
        )?;
        if self.rows.len() == self.rows.capacity() {
            let old = self.rows.capacity();
            let count = old.saturating_mul(2).clamp(16, MAX_OBSERVATIONS);
            // Both old and new allocations may coexist during growth.
            ledger.reserve(count * size_of::<Observation>())?;
            self.rows
                .try_reserve_exact(count - self.rows.len())
                .map_err(|_| ledger.allocation())?;
            ledger
                .reserve(self.rows.capacity().saturating_sub(count) * size_of::<Observation>())?;
            ledger.release(old * size_of::<Observation>());
        }
        ledger.reserve(path.len())?;
        let mut owned = String::new();
        owned
            .try_reserve_exact(path.len())
            .map_err(|_| ledger.allocation())?;
        ledger.reserve(owned.capacity().saturating_sub(path.len()))?;
        owned.push_str(path);
        work.charge((self.rows.len() - low).saturating_mul(size_of::<Observation>()))?;
        self.rows.insert(
            low,
            Observation {
                root,
                path: owned,
                value,
                seen: true,
            },
        );
        Ok(())
    }
}
pub(super) struct Work {
    pub used: usize,
    pub maximum: usize,
}
impl Work {
    pub fn charge(&mut self, amount: usize) -> Result<(), LoadError> {
        self.used = self.used.saturating_add(amount);
        check_limit("native namespace work bytes", self.maximum, self.used)
    }
}
