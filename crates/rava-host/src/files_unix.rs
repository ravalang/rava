//! Descriptor-relative filesystem boundary. Unsafe calls use owned descriptors,
//! checked local names, initialized stat storage and immediately owned handles.
#![allow(unsafe_code)]
use super::files::{
    self, Budget, Change, ChangeReceipt, EntryKind, Failure, Info, Issue, Item, Result,
};
use super::{Persistence, unix};
use std::{
    ffi::{CStr, CString},
    fs::File,
    os::fd::{AsRawFd, FromRawFd, IntoRawFd},
};

fn error(e: std::io::Error) -> Failure {
    Issue::from(e).into()
}
impl From<std::io::Error> for Issue {
    fn from(e: std::io::Error) -> Self {
        match e.raw_os_error() {
            Some(libc::ENOENT) => Self::Missing,
            Some(libc::EACCES | libc::EPERM) => Self::Denied,
            Some(libc::EEXIST) => Self::AlreadyExists,
            Some(libc::ENOTDIR) => Self::NotADirectory,
            Some(libc::EISDIR) => Self::IsADirectory,
            Some(libc::ENOTEMPTY) => Self::NotEmpty,
            Some(libc::ELOOP) => Self::LinkInPath,
            Some(libc::ENOTSUP | libc::ENOSYS) => Self::UnsupportedGuarantee,
            _ => Self::Other("filesystem"),
        }
    }
}
fn last() -> Failure {
    error(std::io::Error::last_os_error())
}
fn local(name: &[u8]) -> Result<CString> {
    if !files::name(name) {
        return Err(Issue::Denied.into());
    }
    CString::new(name).map_err(|_| Issue::Denied.into())
}
fn stat(dir: &File, name: &[u8]) -> Result<libc::stat> {
    let name = local(name)?;
    let mut s = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            s.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } < 0
    {
        return Err(last());
    }
    Ok(unsafe { s.assume_init() })
}
fn descriptor_stat(dir: &File) -> Result<libc::stat> {
    let mut s = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(dir.as_raw_fd(), s.as_mut_ptr()) } < 0 {
        return Err(last());
    }
    Ok(unsafe { s.assume_init() })
}
fn kind(s: &libc::stat) -> EntryKind {
    match s.st_mode & libc::S_IFMT {
        libc::S_IFREG => EntryKind::File,
        libc::S_IFDIR => EntryKind::Directory,
        libc::S_IFLNK => EntryKind::Link,
        _ => EntryKind::Other,
    }
}
fn info(s: &libc::stat) -> Info {
    Info {
        kind: kind(s),
        size: u64::try_from(s.st_size).unwrap_or(0),
        modified: Some(i128::from(s.st_mtime) * 1_000_000_000 + i128::from(s.st_mtime_nsec)),
    }
}
fn directory_at(parent: &File, name: &[u8]) -> Result<File> {
    if kind(&stat(parent, name)?) == EntryKind::Link {
        return Err(Issue::LinkInPath.into());
    }
    let child = unix::open_at(parent.as_raw_fd(), name, libc::O_RDONLY | libc::O_DIRECTORY)
        .map_err(error)?;
    let ancestor = unix::open_at(child.as_raw_fd(), b"..", libc::O_RDONLY | libc::O_DIRECTORY)
        .map_err(error)?;
    let expected = descriptor_stat(parent)?;
    let observed = descriptor_stat(&ancestor)?;
    if expected.st_dev != observed.st_dev || expected.st_ino != observed.st_ino {
        return Err(Issue::Denied.into());
    }
    Ok(child)
}
pub(super) fn directory(root: &File, path: &str) -> Result<File> {
    files::path(path)?;
    let mut current = root.try_clone().map_err(error)?;
    for part in path.split('/').filter(|s| !s.is_empty()) {
        current = directory_at(&current, part.as_bytes())?;
    }
    Ok(current)
}
fn parent(root: &File, path: &str) -> Result<(File, Vec<u8>)> {
    files::path(path)?;
    if path.is_empty() {
        return Err(Issue::Denied.into());
    }
    let (prefix, name) = path.rsplit_once('/').unwrap_or(("", path));
    Ok((directory(root, prefix)?, name.as_bytes().to_vec()))
}
pub(super) fn metadata(root: &File, path: &str, b: &mut Budget<'_>) -> Result<Info> {
    b.visit(path.len() + 1)?;
    files::path(path)?;
    if path.is_empty() {
        Ok(info(&descriptor_stat(root)?))
    } else {
        let (p, n) = parent(root, path)?;
        Ok(info(&stat(&p, &n)?))
    }
}
struct Directory(*mut libc::DIR);
impl Drop for Directory {
    fn drop(&mut self) {
        unsafe { libc::closedir(self.0) };
    }
}
fn reset_errno() {
    unsafe {
        #[cfg(target_os = "macos")]
        {
            *libc::__error() = 0;
        }
        #[cfg(target_os = "linux")]
        {
            *libc::__errno_location() = 0;
        }
    }
}
fn names(dir: &File, b: &mut Budget<'_>) -> Result<Vec<Item>> {
    // A fresh open description has its own directory cursor (dup would share it).
    b.hold(8192)?;
    let fd = unix::open_at(dir.as_raw_fd(), b".", libc::O_RDONLY | libc::O_DIRECTORY)
        .map_err(error)?
        .into_raw_fd();
    let raw = unsafe { libc::fdopendir(fd) };
    if raw.is_null() {
        let e = last();
        drop(unsafe { File::from_raw_fd(fd) });
        return Err(e);
    }
    let cursor = Directory(raw);
    let mut items = Vec::new();
    loop {
        b.visit(1)?;
        reset_errno();
        let entry = unsafe { libc::readdir(cursor.0) };
        if entry.is_null() {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() != Some(0) {
                return Err(error(e));
            }
            break;
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
        if name == b"." || name == b".." {
            continue;
        }
        b.entry()?;
        let name = b.copy(name)?;
        let details = info(&stat(dir, &name)?);
        b.push(
            &mut items,
            Item {
                parent: Vec::new(),
                name,
                info: details,
                depth: 1,
            },
        )?;
    }
    b.order(&mut items)?;
    b.bytes -= 8192;
    Ok(items)
}
pub(super) fn listing(
    root: &File,
    path: &str,
    depth: usize,
    b: &mut Budget<'_>,
) -> Result<Vec<Item>> {
    let dir = directory(root, path)?;
    if depth == 0 {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let mut ancestry = Vec::new();
    walk(&dir, depth, &mut ancestry, &mut out, b)?;
    Ok(out)
}
fn walk(
    dir: &File,
    remaining: usize,
    ancestry: &mut Vec<Vec<u8>>,
    out: &mut Vec<Item>,
    b: &mut Budget<'_>,
) -> Result<()> {
    let children = names(dir, b)?;
    if ancestry.len() >= 128 && !children.is_empty() {
        return Err(Failure::Depth);
    }
    for mut item in children {
        b.visit(1)?;
        item.parent = b.parent(ancestry)?;
        item.depth = ancestry.len() + 1;
        let child = if item.info.kind == EntryKind::Directory && remaining > 1 {
            Some(directory_at(dir, &item.name)?)
        } else {
            None
        };
        let nested_name = if child.is_some() {
            Some(b.copy(&item.name)?)
        } else {
            None
        };
        b.push(out, item)?;
        if let (Some(child), Some(name)) = (child, nested_name) {
            b.push(ancestry, name)?;
            walk(&child, remaining - 1, ancestry, out, b)?;
            ancestry.pop();
        }
    }
    Ok(())
}
fn unlink(dir: &File, name: &[u8], is_directory: bool) -> Result<()> {
    let name = local(name)?;
    if unsafe {
        libc::unlinkat(
            dir.as_raw_fd(),
            name.as_ptr(),
            if is_directory { libc::AT_REMOVEDIR } else { 0 },
        )
    } < 0
    {
        Err(last())
    } else {
        Ok(())
    }
}
fn mkdir(dir: &File, name: &[u8]) -> Result<()> {
    let name = local(name)?;
    if unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) } < 0 {
        Err(last())
    } else {
        Ok(())
    }
}
fn sync(dir: &File, persistence: Persistence) -> Result<()> {
    if persistence == Persistence::Durable {
        dir.sync_all()
            .map_err(|_| Failure::Domain(Issue::UnsupportedGuarantee))?;
    }
    Ok(())
}
pub(super) fn rename(from: &File, name: &[u8], to: &File, target: &[u8]) -> Result<()> {
    let name = local(name)?;
    let target = local(target)?;
    #[cfg(target_os = "macos")]
    let status = unsafe {
        libc::renameatx_np(
            from.as_raw_fd(),
            name.as_ptr(),
            to.as_raw_fd(),
            target.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    #[cfg(target_os = "linux")]
    let status = unsafe {
        libc::renameat2(
            from.as_raw_fd(),
            name.as_ptr(),
            to.as_raw_fd(),
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if status < 0 { Err(last()) } else { Ok(()) }
}
pub(super) fn change(
    root: &File,
    path: &str,
    destination: Option<&str>,
    action: Change,
    persistence: Persistence,
    b: &mut Budget<'_>,
) -> Result<ChangeReceipt> {
    files::path(path)?;
    if path.is_empty() {
        return Err(Issue::Denied.into());
    }
    b.hold(path.len() + 128)?;
    b.visit(path.len() + 1)?;
    let mut completed = 0;
    let result = (|| {
        if let Change::CreateParents = action {
            let mut dir = root.try_clone().map_err(error)?;
            for name in path.split('/') {
                b.visit(1)?;
                match stat(&dir, name.as_bytes()) {
                    Ok(_) => {
                        dir = directory_at(&dir, name.as_bytes())?;
                        continue;
                    }
                    Err(Failure::Domain(Issue::Missing)) => {}
                    Err(e) => return Err(e),
                }
                b.entry()?;
                match mkdir(&dir, name.as_bytes()) {
                    Ok(()) => {
                        completed += 1;
                        sync(&directory_at(&dir, name.as_bytes())?, persistence)?;
                        sync(&dir, persistence)?;
                    }
                    Err(Failure::Domain(Issue::AlreadyExists)) => {}
                    Err(e) => return Err(e),
                }
                dir = directory_at(&dir, name.as_bytes())?;
            }
            return Ok(());
        }
        let (dir, name) = parent(root, path)?;
        match action {
            Change::Create => {
                b.entry()?;
                mkdir(&dir, &name)?;
                completed = 1;
                sync(&directory_at(&dir, &name)?, persistence)?;
                sync(&dir, persistence)?;
            }
            Change::RemoveFile | Change::RemoveEmpty => {
                b.entry()?;
                let details = stat(&dir, &name)?;
                if matches!(action, Change::RemoveFile) && kind(&details) == EntryKind::Directory {
                    return Err(Issue::IsADirectory.into());
                }
                if matches!(action, Change::RemoveEmpty) && kind(&details) != EntryKind::Directory {
                    return Err(Issue::NotADirectory.into());
                }
                unlink(&dir, &name, matches!(action, Change::RemoveEmpty))?;
                completed = 1;
                sync(&dir, persistence)?;
            }
            Change::Move => {
                b.entry()?;
                let (target_dir, target) = parent(root, destination.ok_or(Issue::Denied)?)?;
                rename(&dir, &name, &target_dir, &target)?;
                completed = 1;
                sync(&dir, persistence)?;
                sync(&target_dir, persistence)?;
            }
            Change::RemoveTree => {
                // Admission scans the complete tree before the first mutation.
                let target = directory_at(&dir, &name)?;
                let mut pending = Vec::new();
                let mut ancestry = Vec::new();
                walk(&target, usize::MAX, &mut ancestry, &mut pending, b)?;
                b.entry()?;
                b.postorder(&mut pending)?;
                for item in &pending {
                    b.visit(1)?;
                    let mut owner = target.try_clone().map_err(error)?;
                    for part in &item.parent {
                        owner = directory_at(&owner, part)?;
                    }
                    unlink(&owner, &item.name, item.info.kind == EntryKind::Directory)?;
                    completed += 1;
                    sync(&owner, persistence)?;
                }
                b.visit(0)?;
                unlink(&dir, &name, true)?;
                completed += 1;
                sync(&dir, persistence)?;
            }
            Change::CreateParents => unreachable!(),
        }
        Ok(())
    })();
    result.map_err(|e| files::partial(e, completed))?;
    Ok(ChangeReceipt {
        path: path.to_owned(),
        entries: completed,
        persistence: if persistence == Persistence::Durable {
            Persistence::Durable
        } else {
            Persistence::Written
        },
    })
}

pub(super) fn entry_identity(root: &File, path: &str) -> Result<(u64, u64)> {
    let stat = if path.is_empty() {
        descriptor_stat(root)?
    } else {
        let (parent, name) = parent(root, path)?;
        stat(&parent, &name)?
    };
    Ok((stat.st_dev as u64, stat.st_ino as u64))
}

/// Exclusive mkdir followed by identity capture under the cooperating namespace
/// lock. If capture fails, undo this newly created empty entry once.
pub(super) fn create_owned(
    parent: &File,
    name: &[u8],
    cleanup: &mut Option<crate::process_guard::Ticket>,
) -> Result<(File, (u64, u64))> {
    create_owned_checked(parent, name, cleanup, false, false)
}
fn create_owned_checked(
    parent: &File,
    name: &[u8],
    cleanup: &mut Option<crate::process_guard::Ticket>,
    capture_failure: bool,
    rollback_failure: bool,
) -> Result<(File, (u64, u64))> {
    use std::os::unix::fs::MetadataExt;
    mkdir(parent, name)?;
    let captured = (|| {
        let child = directory_at(parent, name)?;
        if capture_failure {
            return Err(Issue::Other("capture-injected").into());
        }
        let m = child.metadata().map_err(Issue::from)?;
        Ok((child, (m.dev(), m.ino())))
    })();
    match captured {
        Ok(value) => Ok(value),
        Err(error) => {
            // Early acquisition has no driver yet: arm its reserved cleanup
            // ticket before rollback and settle it after the sole attempt.
            if let Some(ticket) = cleanup.as_ref() {
                ticket.cancel();
            }
            let rollback = if rollback_failure {
                Err(Issue::Other("rollback-injected").into())
            } else {
                unlink(parent, name, true)
            };
            if let Some(ticket) = cleanup.take() {
                ticket.settle();
            }
            match rollback {
                Ok(()) => Err(error),
                Err(_) => Err(Issue::Interrupted(files::Progress {
                    completed: 1,
                    uncertain: false,
                })
                .into()),
            }
        }
    }
}

#[cfg(test)]
mod temporary_tests {
    use super::*;
    #[test]
    fn capture_failure_rolls_back_once_and_reports_a_retained_creation() {
        let root =
            std::env::temp_dir().join(format!("rava-temporary-rollback-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let parent = File::open(&root).unwrap();
        let guard = crate::process_guard::ProcessGuard::local().unwrap();
        for rollback_failure in [false, true] {
            let mut ticket = Some(guard.reserve(crate::RELEASE_CLEANUP_GRACE).unwrap());
            let result =
                create_owned_checked(&parent, b"child", &mut ticket, true, rollback_failure);
            assert!(ticket.is_none(), "rollback ticket settled");
            if rollback_failure {
                assert!(matches!(
                    result,
                    Err(Failure::Domain(Issue::Interrupted(files::Progress {
                        completed: 1,
                        uncertain: false
                    })))
                ));
                assert!(root.join("child").is_dir());
                std::fs::remove_dir(root.join("child")).unwrap();
            } else {
                assert!(matches!(
                    result,
                    Err(Failure::Domain(Issue::Other("capture-injected")))
                ));
                assert!(!root.join("child").exists());
            }
        }
        std::fs::remove_dir(root).unwrap();
    }
}
