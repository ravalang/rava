//! Serialize cooperating namespace mutations and retain owned entry identities.
use super::*;
use crate::files::{Budget, Failure, Issue, Result};
use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Identity {
    Real(u64, u64),
    Memory(PathBuf),
}
#[derive(Debug)]
pub(super) struct Lease {
    protected: Vec<Identity>,
}
#[derive(Debug, Default)]
pub(super) struct Table {
    leases: Vec<std::sync::Weak<Lease>>,
}
pub(super) type Shared = Arc<Mutex<Table>>;
fn real(file: &std::fs::File) -> Result<Identity> {
    let metadata = file.metadata().map_err(Issue::from)?;
    Ok(Identity::Real(metadata.dev(), metadata.ino()))
}
impl Table {
    pub(super) fn admit(
        &mut self,
        protected: Vec<Identity>,
        b: &mut Budget<'_>,
    ) -> Result<Arc<Lease>> {
        self.reserve(b)?;
        Ok(self.admit_reserved(protected))
    }
    // The caller holds this table's namespace lock through insertion.
    pub(super) fn reserve(&mut self, b: &mut Budget<'_>) -> Result<()> {
        b.visit(self.leases.len())?;
        self.leases.retain(|p| p.strong_count() > 0);
        if self.leases.len() >= 65_536 {
            return Err(Failure::Allocation);
        }
        b.hold(std::mem::size_of::<Lease>() + 2 * std::mem::size_of::<usize>())?;
        b.hold(
            self.leases
                .capacity()
                .checked_mul(std::mem::size_of::<std::sync::Weak<Lease>>())
                .ok_or(Failure::Allocation)?,
        )?;
        b.push(&mut self.leases, std::sync::Weak::new())?;
        self.leases.pop();
        Ok(())
    }
    pub(super) fn admit_reserved(&mut self, protected: Vec<Identity>) -> Arc<Lease> {
        assert!(self.leases.len() < self.leases.capacity());
        let lease = Arc::new(Lease { protected });
        self.leases.push(Arc::downgrade(&lease));
        lease
    }
    pub(super) fn check(
        &self,
        storage: &Storage,
        path: &str,
        ignored: Option<&Arc<Lease>>,
        b: &mut Budget<'_>,
    ) -> Result<()> {
        b.visit(
            path.len()
                .checked_add(self.leases.len())
                .ok_or(Failure::Steps)?,
        )?;
        b.hold(
            path.len()
                .checked_mul(3)
                .and_then(|n| n.checked_add(4096))
                .ok_or(Failure::Allocation)?,
        )?;
        let identity = match storage {
            Storage::Real(root) => match crate::files_unix::entry_identity(root, path) {
                Ok((dev, ino)) => Identity::Real(dev, ino),
                Err(Failure::Domain(Issue::Missing)) => return Ok(()),
                Err(error) => return Err(error),
            },
            Storage::Memory(_, root) => Identity::Memory(crate::files_memory::join_path(
                &crate::files_memory::budgeted_root(root, b)?,
                std::iter::once(path.as_bytes()),
                b,
            )?),
            Storage::None => return Err(Issue::Denied.into()),
        };
        for lease in self.leases.iter().filter_map(std::sync::Weak::upgrade) {
            if ignored.is_some_and(|own| Arc::ptr_eq(own, &lease)) {
                continue;
            }
            for protected in &lease.protected {
                b.visit(1)?;
                let same = match (protected, &identity) {
                    (Identity::Memory(a), Identity::Memory(z)) => {
                        use std::os::unix::ffi::OsStrExt;
                        b.visit(
                            a.as_os_str()
                                .as_bytes()
                                .len()
                                .checked_add(z.as_os_str().as_bytes().len())
                                .ok_or(Failure::Steps)?,
                        )?;
                        a == z
                    }
                    _ => *protected == identity,
                };
                if same {
                    return Err(Issue::Denied.into());
                }
            }
        }
        Ok(())
    }
}
pub(super) fn real_protection(
    parent: &std::fs::File,
    child: &std::fs::File,
    b: &mut Budget<'_>,
) -> Result<Vec<Identity>> {
    let mut protected = Vec::new();
    b.push(&mut protected, real(child)?)?;
    let mut directory = parent.try_clone().map_err(Issue::from)?;
    for _ in 0..256 {
        b.visit(1)?;
        let current = real(&directory)?;
        b.push(&mut protected, current.clone())?;
        let ancestor = unix::open_at(
            directory.as_raw_fd(),
            b"..",
            libc::O_RDONLY | libc::O_DIRECTORY,
        )
        .map_err(Issue::from)?;
        if real(&ancestor)? == current {
            return Ok(protected);
        }
        directory = ancestor;
    }
    Err(Failure::Depth)
}
pub(super) fn memory_protection(path: &Path, b: &mut Budget<'_>) -> Result<Vec<Identity>> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let mut protected = Vec::new();
    for path in path.ancestors() {
        b.visit(1)?;
        let copy = PathBuf::from(std::ffi::OsString::from_vec(
            b.copy(path.as_os_str().as_bytes())?,
        ));
        b.push(&mut protected, Identity::Memory(copy))?;
    }
    Ok(protected)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn budget(c: &transport::Cancellation, steps: usize) -> Budget<'_> {
        Budget {
            maximum_entries: usize::MAX,
            maximum_bytes: 1 << 20,
            maximum_steps: steps,
            entries: 0,
            bytes: 0,
            retained_metadata: 0,
            steps: 0,
            cancellation: c,
            active: Vec::new(),
        }
    }
    #[test]
    fn lease_identity_comparisons_have_exact_and_one_below_step_admission() {
        let root = PathBuf::from(format!("/{}", "x".repeat(2000)));
        let mut nodes = files_memory::Tree::default();
        let storage = Storage::Memory(Arc::default(), nodes.root(root.clone()));
        let mut table = Table::default();
        let c = transport::Cancellation::default();
        let kept = table
            .admit(
                vec![
                    Identity::Memory(root.join("other")),
                    Identity::Memory(root.join("protected")),
                ],
                &mut budget(&c, usize::MAX),
            )
            .unwrap();
        let mut measured = budget(&c, usize::MAX);
        assert_eq!(
            table.check(&storage, "protected", None, &mut measured),
            Err(Failure::Domain(Issue::Denied))
        );
        assert!(measured.steps > 8000);
        assert_eq!(
            table.check(
                &storage,
                "protected",
                None,
                &mut budget(&c, measured.steps - 1)
            ),
            Err(Failure::Steps)
        );
        assert_eq!(
            table.check(&storage, "protected", None, &mut budget(&c, measured.steps)),
            Err(Failure::Domain(Issue::Denied))
        );
        drop(kept);
    }
}
