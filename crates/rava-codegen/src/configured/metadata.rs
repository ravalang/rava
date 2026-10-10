use crate::BuildError;
use rava_source::{
    Diagnostic,
    diagnostic::{Explanation, FactValue, Reason},
};
use std::{
    mem::size_of,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

pub(super) const MAXIMUM: usize = rava_source::configuration::MAX_CONFIGURATION_BYTES;
pub(super) const MAX_PATH: usize = 4096;

pub(super) fn limit(resource: &str, maximum: usize, observed: usize) -> BuildError {
    let mut explanation = Explanation::new(Reason::BackendLimit);
    explanation.fact(
        FactValue::Operation("prepare the configured native build".into()),
        None,
    );
    explanation.fact(
        FactValue::Budget {
            name: resource.into(),
            maximum: Some(maximum as u64),
            observed: Some(observed as u64),
        },
        None,
    );
    BuildError::from_diagnostic(
        Diagnostic::error(
            "E_LIMIT",
            format!(
                "The configured native build needs {observed} {resource}; its limit is {maximum}."
            ),
        )
        .explained(explanation),
    )
}

#[derive(Clone, Copy)]
pub(super) struct Budget {
    used: usize,
}
impl Budget {
    pub(super) fn new(retained: usize) -> Result<Self, BuildError> {
        let mut result = Self { used: 0 };
        result.reserve(retained)?;
        Ok(result)
    }
    pub(super) fn used(self) -> usize {
        self.used
    }
    pub(super) fn remaining(self) -> usize {
        MAXIMUM - self.used
    }
    pub(super) fn check(self, additional: usize) -> Result<(), BuildError> {
        let demand = self.used.saturating_add(additional);
        if demand > MAXIMUM {
            Err(limit("metadata bytes", MAXIMUM, demand))
        } else {
            Ok(())
        }
    }
    pub(super) fn reserve(&mut self, additional: usize) -> Result<(), BuildError> {
        self.check(additional)?;
        self.used += additional;
        Ok(())
    }
    pub(super) fn release(&mut self, bytes: usize) {
        self.used = self
            .used
            .checked_sub(bytes)
            .expect("owned metadata release");
    }
    pub(super) fn allocation(self) -> BuildError {
        let mut diagnostic = limit("metadata bytes", MAXIMUM, self.used).diagnostic();
        // Allocation failure can occur below the semantic ceiling. Retain that
        // distinction in the headline while preserving the admitted demand.
        diagnostic.message =
            "Rava could not reserve the configured build's metadata storage.".into();
        BuildError::from_diagnostic(diagnostic)
    }
    /// The containing owner has already admitted this PathBuf header.
    pub(super) fn copy_path(&mut self, path: &Path) -> Result<PathBuf, BuildError> {
        self.join_path(path, None)
    }
    pub(super) fn join_path(
        &mut self,
        parent: &Path,
        leaf: Option<&Path>,
    ) -> Result<PathBuf, BuildError> {
        let length = parent
            .as_os_str()
            .as_bytes()
            .len()
            .saturating_add(leaf.map_or(0, |leaf| {
                1usize.saturating_add(leaf.as_os_str().as_bytes().len())
            }));
        if length > MAX_PATH {
            return Err(limit("path bytes", MAX_PATH, length));
        }
        self.reserve(length)?;
        let mut path = PathBuf::new();
        path.try_reserve_exact(length)
            .map_err(|_| self.allocation())?;
        self.reserve(path.capacity().saturating_sub(length))?;
        path.push(parent);
        if let Some(leaf) = leaf {
            path.push(leaf);
        }
        Ok(path)
    }
    pub(super) fn temporary_path(
        &mut self,
        parent: &Path,
        leaf: &Path,
    ) -> Result<PathBuf, BuildError> {
        self.reserve(size_of::<PathBuf>())?;
        self.join_path(parent, Some(leaf))
    }
}
