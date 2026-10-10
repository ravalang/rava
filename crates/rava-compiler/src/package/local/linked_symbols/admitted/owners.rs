//! Exact borrowed owners acquire independent canonical and derived ranks.
use super::*;

pub(super) struct OwnerRecord<'a> {
    pub(super) owner: &'a ModuleIdentity,
    pub(super) canonical: Vec<u8>,
    pub(super) canonical_rank: usize,
    pub(super) derived_rank: usize,
}
pub(super) struct Owners<'a> {
    pub(super) records: Vec<OwnerRecord<'a>>,
    derived: Vec<usize>,
}
impl<'a> Owners<'a> {
    pub(super) fn new(count: usize, ledger: &mut Ledger) -> Result<Self, Diagnostic> {
        Ok(Self {
            records: ledger.vector(count)?,
            derived: ledger.vector(count)?,
        })
    }
    pub(super) fn intern(
        &mut self,
        owner: &'a ModuleIdentity,
        ledger: &mut Ledger,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<usize, Diagnostic> {
        charge(2)?;
        let (mut start, mut end) = (0, self.derived.len());
        while start < end {
            charge(6)?;
            let middle = start + (end - start) / 2;
            let index = self.derived[middle];
            match work::owner(self.records[index].owner, owner, charge)? {
                Ordering::Less => start = middle + 1,
                Ordering::Greater => end = middle,
                Ordering::Equal => return Ok(index),
            }
        }
        charge(4)?;
        if self.records.len() == self.records.capacity()
            || self.derived.len() == self.derived.capacity()
        {
            return Err(invalid(
                "The linked owner inventory needs its declared key cardinality.",
                ledger.at,
            ));
        }
        let owner_bytes = owner_bytes(owner);
        charge(owner_bytes.saturating_mul(12).saturating_add(128))?;
        let canonical = canonical(&ModuleRecord(owner), &mut ledger.budget, ledger.at)?;
        ledger.observe();
        charge(self.derived.len() - start + 3)?;
        let index = self.records.len();
        self.records.push(OwnerRecord {
            owner,
            canonical,
            canonical_rank: usize::MAX,
            derived_rank: usize::MAX,
        });
        self.derived.insert(start, index);
        Ok(index)
    }
    pub(super) fn rank(
        &mut self,
        ledger: &mut Ledger,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        let mut canonical = ledger.vector(self.records.len())?;
        charge(self.records.len())?;
        canonical.extend(0..self.records.len());
        let records = &self.records;
        sort::sort(&mut canonical, charge, |&a, &b, charge| {
            charge(2)?;
            work::bytes(&records[a].canonical, &records[b].canonical, charge)
        })?;
        for (rank, &index) in canonical.iter().enumerate() {
            charge(3)?;
            self.records[index].canonical_rank = rank;
        }
        for (rank, &index) in self.derived.iter().enumerate() {
            charge(3)?;
            self.records[index].derived_rank = rank;
        }
        let bytes = storage::<usize>(canonical.capacity());
        drop(canonical);
        ledger.release(bytes);
        Ok(())
    }
    pub(super) fn retained_bytes(
        &self,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<usize, Diagnostic> {
        charge(self.records.len() + 2)?;
        Ok(self.records.iter().fold(
            storage::<OwnerRecord<'_>>(self.records.capacity())
                .saturating_add(storage::<usize>(self.derived.capacity())),
            |bytes, owner| bytes.saturating_add(storage::<u8>(owner.canonical.capacity())),
        ))
    }
}

fn owner_bytes(owner: &ModuleIdentity) -> usize {
    let bytes = match owner {
        ModuleIdentity::Project { domain } => domain.len(),
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::len),
        ModuleIdentity::Core { catalog_digest } => catalog_digest.len(),
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => bundle_digest.len().saturating_add(domain.len()),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => {
            instance.len().saturating_add(domain.len())
        }
    };
    bytes.saturating_add(64)
}
