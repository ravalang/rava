//! Sorted canonical module table with admission before allocation.
use super::{ModuleUnit, diagnostics as d};
use rava_source::{Diagnostic, Span, identity::ModuleIdentity};
use std::{collections::BTreeMap, mem::size_of, ops::Index, slice};

#[derive(Clone, Debug, Default)]
pub struct ModuleTable {
    units: Vec<ModuleUnit>,
}
impl ModuleTable {
    pub(super) fn from_admitted_units(mut units: Vec<ModuleUnit>) -> Self {
        units.sort_unstable_by(|a, b| a.owner().cmp(b.owner()));
        debug_assert!(
            units
                .windows(2)
                .all(|pair| pair[0].owner() != pair[1].owner())
        );
        Self { units }
    }

    pub(crate) fn from_legacy(
        units: BTreeMap<String, ModuleUnit>,
        order: Vec<String>,
    ) -> Result<(Self, Vec<ModuleIdentity>), Diagnostic> {
        let mut owners = Vec::new();
        owners.try_reserve_exact(order.len()).map_err(|_| {
            d::limit(
                "module order allocation",
                super::MAX_MODULES as u64,
                order.len() as u64,
                None,
            )
        })?;
        for domain in order {
            owners.push(units[&domain].owner().clone());
        }
        let table = Self::from_units(units.into_values(), 32 * 1024 * 1024, None)?;
        Ok((table, owners))
    }

    pub(crate) fn from_units(
        units: impl ExactSizeIterator<Item = ModuleUnit>,
        maximum_metadata: usize,
        at: Option<Span>,
    ) -> Result<Self, Diagnostic> {
        let bytes = units
            .len()
            .checked_mul(size_of::<ModuleUnit>())
            .and_then(|n| n.checked_add(size_of::<Self>()));
        if bytes.is_none_or(|n| n > maximum_metadata) {
            return Err(d::limit(
                "module table metadata bytes",
                maximum_metadata as u64,
                bytes.unwrap_or(usize::MAX) as u64,
                at,
            ));
        }
        let mut values = Vec::new();
        values.try_reserve_exact(units.len()).map_err(|_| {
            d::limit(
                "module table allocation bytes",
                maximum_metadata as u64,
                bytes.unwrap_or(usize::MAX) as u64,
                at,
            )
        })?;
        values.extend(units);
        values.sort_unstable_by(|a, b| a.owner().cmp(b.owner()));
        if values
            .windows(2)
            .any(|pair| pair[0].owner() == pair[1].owner())
        {
            return Err(d::path(
                "E_MODULE_PATH",
                "module",
                std::path::Path::new(""),
                "Each canonical module may occur once in the package table.",
                at,
                None,
            ));
        }
        Ok(Self { units: values })
    }
    pub(super) fn index_of(&self, owner: &ModuleIdentity) -> Option<usize> {
        self.units
            .binary_search_by(|unit| unit.owner().cmp(owner))
            .ok()
    }
    pub(super) fn at(&self, index: usize) -> &ModuleUnit {
        &self.units[index]
    }
    pub(crate) fn into_units(self) -> Vec<ModuleUnit> {
        self.units
    }
    pub fn get(&self, owner: &ModuleIdentity) -> Option<&ModuleUnit> {
        self.units
            .binary_search_by(|unit| unit.owner().cmp(owner))
            .ok()
            .map(|i| &self.units[i])
    }
    pub fn contains_key(&self, owner: &ModuleIdentity) -> bool {
        self.get(owner).is_some()
    }
    pub fn len(&self) -> usize {
        self.units.len()
    }
    pub fn is_empty(&self) -> bool {
        self.units.is_empty()
    }
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&ModuleIdentity, &ModuleUnit)> {
        self.units.iter().map(pair)
    }
    pub fn keys(&self) -> impl ExactSizeIterator<Item = &ModuleIdentity> {
        self.units.iter().map(ModuleUnit::owner)
    }
    pub fn values(&self) -> slice::Iter<'_, ModuleUnit> {
        self.units.iter()
    }
}
fn pair(unit: &ModuleUnit) -> (&ModuleIdentity, &ModuleUnit) {
    (unit.owner(), unit)
}
impl Index<&ModuleIdentity> for ModuleTable {
    type Output = ModuleUnit;
    fn index(&self, owner: &ModuleIdentity) -> &Self::Output {
        self.get(owner).expect("checked canonical module exists")
    }
}
impl<'a> IntoIterator for &'a ModuleTable {
    type Item = (&'a ModuleIdentity, &'a ModuleUnit);
    type IntoIter = std::iter::Map<slice::Iter<'a, ModuleUnit>, fn(&'a ModuleUnit) -> Self::Item>;
    fn into_iter(self) -> Self::IntoIter {
        self.units.iter().map(pair)
    }
}
