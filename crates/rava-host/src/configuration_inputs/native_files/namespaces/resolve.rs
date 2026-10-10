use super::*;
use sha2::{Digest as _, Sha256};

const MAX_LINK_DEPTH: usize = 64;
const ACTIVE_BYTES: usize = size_of::<Vec<String>>();
// The readlink buffer and bounded component walk coexist in each active frame.
const LINK_SCRATCH: usize = MAX_PATH + 1 + PATH_SCRATCH;

impl Pass<'_, '_> {
    pub(super) fn resolve(&mut self, input: &str) -> Result<Resolved, LoadError> {
        self.ledger.reserve(MAX_PATH + ACTIVE_BYTES)?;
        let mut path = String::new();
        path.try_reserve_exact(MAX_PATH)
            .map_err(|_| self.ledger.allocation())?;
        self.ledger
            .reserve(path.capacity().saturating_sub(MAX_PATH))?;
        let mut active = vector::<String>(MAX_LINK_DEPTH, self.ledger)?;
        let kind = self.walk(input, &mut path, &mut active, 0)?;
        self.ledger
            .release(ACTIVE_BYTES + active.capacity() * size_of::<String>());
        Ok(Resolved { path, kind })
    }
    fn walk(
        &mut self,
        input: &str,
        path: &mut String,
        active: &mut Vec<String>,
        depth: usize,
    ) -> Result<Option<EntryKind>, LoadError> {
        self.work.charge(input.len() + 1)?;
        check_limit("native namespace path bytes", MAX_PATH, input.len())?;
        if input.contains(['\0', '\\']) {
            return Err(LoadError::Invalid(
                "native alias target contains NUL or backslash",
            ));
        }
        let input = if input.starts_with('/') {
            let tail = absolute_tail(self.root, input)?;
            path.clear();
            tail
        } else {
            input
        };
        check_limit(
            "native namespace path components",
            128,
            input.split('/').count(),
        )?;
        let mut kind = Some(EntryKind::Directory);
        self.directory(path)?;
        for part in input.split('/') {
            self.work.charge(part.len() + path.len() + 1)?;
            if kind != Some(EntryKind::Directory) {
                return Err(LoadError::Changed);
            }
            if part.is_empty() || part == "." {
                continue;
            }
            if part == ".." {
                if path.is_empty() {
                    return Err(LoadError::Invalid("native alias leaves its inventory root"));
                }
                path.truncate(path.rfind('/').unwrap_or(0));
                self.directory(path)?;
                continue;
            }
            let directory = self.directory(path)?;
            let parent_len = path.len();
            let length = parent_len
                .saturating_add(usize::from(parent_len != 0))
                .saturating_add(part.len());
            check_limit("native namespace path bytes", MAX_PATH, length)?;
            check_limit(
                "native namespace path components",
                128,
                path.bytes().filter(|b| *b == b'/').count() + usize::from(parent_len != 0) + 1,
            )?;
            if parent_len != 0 {
                path.push('/')
            }
            path.push_str(part);
            let entry = match directory.inspect(OsStr::new(part)) {
                Ok(value) => value,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let parent = directory.metadata().map_err(io_error)?;
                    self.record(path, state::Value::Absent((parent.dev(), parent.ino())))?;
                    self.reopened(&path[..parent_len], &directory)?;
                    // A concurrent creation is detected within this observation.
                    match directory.inspect(OsStr::new(part)) {
                        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                        _ => return Err(LoadError::Changed),
                    }
                }
                Err(error) => return Err(io_error(error)),
            };
            match entry.kind {
                EntryKind::Directory => {
                    let opened = self.directory(path)?;
                    let meta = opened.metadata().map_err(io_error)?;
                    if (meta.dev(), meta.ino()) != (entry.device, entry.inode) {
                        return Err(LoadError::Changed);
                    }
                    kind = Some(EntryKind::Directory);
                }
                EntryKind::File => kind = Some(EntryKind::File),
                EntryKind::Other => return Err(LoadError::Changed),
                EntryKind::Link => {
                    check_limit("native active link depth", MAX_LINK_DEPTH, depth + 1)?;
                    for prior in active.iter() {
                        self.work.charge(prior.len() + path.len() + 1)?;
                        if prior == path {
                            return Err(LoadError::Invalid("native alias contains a cycle"));
                        }
                    }
                    self.ledger.reserve(path.len())?;
                    let mut alias = String::new();
                    alias
                        .try_reserve_exact(path.len())
                        .map_err(|_| self.ledger.allocation())?;
                    self.ledger
                        .reserve(alias.capacity().saturating_sub(path.len()))?;
                    alias.push_str(path);
                    active.push(alias);
                    self.ledger.reserve(LINK_SCRATCH)?;
                    let mut buffer = [0u8; MAX_PATH + 1];
                    let raw = directory
                        .read_link(OsStr::new(part), &mut buffer)
                        .map_err(io_error)?
                        .as_bytes();
                    self.work.charge(raw.len())?;
                    let target = std::str::from_utf8(raw)
                        .map_err(|_| LoadError::Invalid("native alias target requires UTF-8"))?;
                    if directory.inspect(OsStr::new(part)).map_err(io_error)? != entry {
                        return Err(LoadError::Changed);
                    }
                    self.record(path, state::Value::Link(entry, Sha256::digest(raw).into()))?;
                    self.reopened(&path[..parent_len], &directory)?;
                    let mut original_parent = [0u8; MAX_PATH];
                    original_parent[..parent_len].copy_from_slice(&path.as_bytes()[..parent_len]);
                    path.truncate(parent_len);
                    kind = self.walk(target, path, active, depth + 1)?;
                    let parent = std::str::from_utf8(&original_parent[..parent_len])
                        .expect("copied UTF-8 parent");
                    self.reopened(parent, &directory)?;
                    if directory.inspect(OsStr::new(part)).map_err(io_error)? != entry {
                        return Err(LoadError::Changed);
                    }
                    let alias = active.pop().expect("active alias frame");
                    self.ledger.release(LINK_SCRATCH + alias.capacity());
                    drop(alias);
                    if kind.is_none() || path.is_empty() {
                        return Err(LoadError::Changed);
                    }
                }
            }
            if entry.kind != EntryKind::Link {
                self.reopened(&path[..parent_len], &directory)?;
            }
        }
        Ok(kind)
    }
}

fn absolute_tail<'a>(root: &Root<'_>, path: &'a str) -> Result<&'a str, LoadError> {
    let mut best = None;
    for prefix in [root.selected, root.canonical.as_path()] {
        let prefix = prefix.as_os_str().as_bytes();
        let tail = if prefix == b"/" {
            path.as_bytes().strip_prefix(b"/")
        } else {
            path.as_bytes().strip_prefix(prefix).and_then(|tail| {
                if tail.is_empty() {
                    Some(tail)
                } else {
                    tail.strip_prefix(b"/")
                }
            })
        };
        if let Some(tail) = tail
            && best.is_none_or(|(length, _)| prefix.len() > length)
        {
            best = Some((prefix.len(), tail));
        }
    }
    let (_, tail) = best.ok_or(LoadError::Invalid(
        "native absolute alias leaves its inventory root",
    ))?;
    std::str::from_utf8(tail).map_err(|_| LoadError::Invalid("native alias path requires UTF-8"))
}
