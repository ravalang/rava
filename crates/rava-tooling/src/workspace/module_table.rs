//! Fallibly reserved canonical tables, sorted by full module identity.
use super::*;
use std::ops::Index;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleTable<T>(Vec<(ModuleIdentity, T)>);
impl<T> Default for ModuleTable<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}
impl<T> ModuleTable<T> {
    pub(crate) fn with_capacity(count: usize) -> Result<Self, WorkspaceError> {
        let mut rows = Vec::new();
        rows.try_reserve_exact(count)
            .map_err(|_| WorkspaceError::limit("editor module rows", 640, count))?;
        Ok(Self(rows))
    }
    pub(crate) fn push_sorted(&mut self, owner: ModuleIdentity, value: T) {
        assert!(self.0.last().is_none_or(|(old, _)| old < &owner));
        assert!(self.0.len() < self.0.capacity());
        self.0.push((owner, value));
    }
    pub fn get(&self, owner: &ModuleIdentity) -> Option<&T> {
        self.0
            .binary_search_by(|(key, _)| key.cmp(owner))
            .ok()
            .map(|index| &self.0[index].1)
    }
    pub fn contains_key(&self, owner: &ModuleIdentity) -> bool {
        self.get(owner).is_some()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&ModuleIdentity, &T)> {
        self.0.iter().map(|(key, value)| (key, value))
    }
    pub fn keys(&self) -> impl Iterator<Item = &ModuleIdentity> {
        self.0.iter().map(|(key, _)| key)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
impl<T> Index<&ModuleIdentity> for ModuleTable<T> {
    type Output = T;
    fn index(&self, owner: &ModuleIdentity) -> &T {
        self.get(owner).expect("retained module owner")
    }
}
impl<'a, T> IntoIterator for &'a ModuleTable<T> {
    type Item = (&'a ModuleIdentity, &'a T);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (ModuleIdentity, T)>,
        fn(&(ModuleIdentity, T)) -> (&ModuleIdentity, &T),
    >;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(|(key, value)| (key, value))
    }
}
#[cfg(test)]
impl<T> ModuleTable<T> {
    pub(crate) fn test_rows(rows: impl IntoIterator<Item = (ModuleIdentity, T)>) -> Self {
        let mut rows: Vec<_> = rows.into_iter().collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        Self(rows)
    }
    pub(crate) fn test_replace(&mut self, key: &ModuleIdentity, value: T) {
        let at = self.0.binary_search_by(|(old, _)| old.cmp(key)).unwrap();
        self.0[at].1 = value;
    }
}
