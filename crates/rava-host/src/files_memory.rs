//! Deterministic directory observations for the explicit memory host.
use super::*;
use crate::files::{
    self, Budget, Change, ChangeReceipt, EntryKind, Failure, Info, Issue, Item, Result,
};
use std::os::unix::ffi::OsStrExt;
#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub kind: EntryKind,
}
pub(crate) type Root = Arc<Mutex<Option<PathBuf>>>;
#[derive(Debug, Default)]
pub(crate) struct Tree {
    nodes: BTreeMap<PathBuf, Node>,
    roots: Vec<std::sync::Weak<Mutex<Option<PathBuf>>>>,
}
impl std::ops::Deref for Tree {
    type Target = BTreeMap<PathBuf, Node>;
    fn deref(&self) -> &Self::Target {
        &self.nodes
    }
}
impl std::ops::DerefMut for Tree {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.nodes
    }
}
pub(crate) type Nodes = Arc<Mutex<Tree>>;
impl Tree {
    pub(crate) fn root(&mut self, path: PathBuf) -> Root {
        self.roots.retain(|r| r.strong_count() > 0);
        let root = Arc::new(Mutex::new(Some(path)));
        self.roots.push(Arc::downgrade(&root));
        root
    }
    pub(super) fn bounded_root(&mut self, path: PathBuf, b: &mut Budget<'_>) -> Result<Root> {
        b.visit(self.roots.len())?;
        self.roots.retain(|r| r.strong_count() > 0);
        b.hold(std::mem::size_of::<Mutex<Option<PathBuf>>>() + 2 * std::mem::size_of::<usize>())?;
        b.hold(
            self.roots
                .capacity()
                .checked_mul(std::mem::size_of::<std::sync::Weak<Mutex<Option<PathBuf>>>>())
                .ok_or(Failure::Allocation)?,
        )?;
        let root = Arc::new(Mutex::new(Some(path)));
        b.push(&mut self.roots, Arc::downgrade(&root))?;
        Ok(root)
    }
    fn prepare_moves(
        &self,
        from: &Path,
        to: Option<&Path>,
        b: &mut Budget<'_>,
    ) -> Result<Vec<RootChange>> {
        let mut changes = Vec::new();
        for root in self.roots.iter().filter_map(std::sync::Weak::upgrade) {
            b.visit(1)?;
            let value = root.lock().map_err(|_| Issue::Other("memory-root-lock"))?;
            if let Some(path) = value.as_ref()
                && let Ok(tail) = path.strip_prefix(from)
            {
                let old = copy_path(path, b)?;
                let new = to
                    .map(|to| join_path(to, [tail.as_os_str().as_bytes()].into_iter(), b))
                    .transpose()?;
                drop(value);
                b.push(&mut changes, RootChange { root, old, new })?;
            }
        }
        Ok(changes)
    }
}
struct RootChange {
    root: Root,
    old: PathBuf,
    new: Option<PathBuf>,
}
fn apply_moves(changes: Vec<RootChange>) {
    for change in changes {
        *change.root.lock().unwrap_or_else(|e| e.into_inner()) = change.new;
    }
}
fn copy_path(path: &Path, b: &mut Budget<'_>) -> Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(
        b.copy(path.as_os_str().as_bytes())?,
    )))
}
pub(super) fn join_path<'a>(
    root: &Path,
    parts: impl Iterator<Item = &'a [u8]> + Clone,
    b: &mut Budget<'_>,
) -> Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let initial = root.as_os_str().as_bytes();
    let mut size = initial.len();
    for part in parts.clone().filter(|p| !p.is_empty()) {
        size = size
            .checked_add(usize::from(size > 0) + part.len())
            .ok_or(Failure::Allocation)?;
    }
    b.visit(size)?;
    b.hold(size)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size)
        .map_err(|_| Failure::Allocation)?;
    bytes.extend_from_slice(initial);
    for part in parts.filter(|p| !p.is_empty()) {
        if !bytes.is_empty() {
            bytes.push(b'/');
        }
        bytes.extend_from_slice(part);
    }
    Ok(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}
pub(crate) fn current(root: &Root) -> Result<PathBuf> {
    root.lock()
        .map_err(|_| Issue::Other("memory-root-lock"))?
        .clone()
        .ok_or(Issue::Missing.into())
}
pub(super) fn budgeted_root(root: &Root, b: &mut Budget<'_>) -> Result<PathBuf> {
    let root = root.lock().map_err(|_| Issue::Other("memory-root-lock"))?;
    copy_path(root.as_ref().ok_or(Issue::Missing)?, b)
}
fn budgeted_parents(
    files: &BTreeMap<PathBuf, Arc<Vec<u8>>>,
    nodes: &BTreeMap<PathBuf, Node>,
    root: &Path,
    path: &str,
    b: &mut Budget<'_>,
) -> Result<()> {
    for (end, _) in path.match_indices('/') {
        let at = join_path(root, std::iter::once(&path.as_bytes()[..end]), b)?;
        match find(files, nodes, root, &at).map(|i| i.kind) {
            Some(EntryKind::Directory) => {}
            Some(EntryKind::Link) => return Err(Issue::LinkInPath.into()),
            Some(_) => return Err(Issue::NotADirectory.into()),
            None => return Err(Issue::Missing.into()),
        }
    }
    Ok(())
}
pub(crate) fn preserve_parents(nodes: &mut Tree, root: &Path, path: &Path) {
    let mut p = path.parent();
    while let Some(parent) = p {
        if parent == root || !parent.starts_with(root) {
            break;
        }
        nodes.entry(parent.to_path_buf()).or_insert(Node {
            kind: EntryKind::Directory,
        });
        p = parent.parent();
    }
}
type Locked<'a> = (
    std::sync::MutexGuard<'a, Tree>,
    std::sync::MutexGuard<'a, BTreeMap<PathBuf, Arc<Vec<u8>>>>,
);
fn locks<'a>(files: &'a MemoryFiles, nodes: &'a Nodes) -> Result<Locked<'a>> {
    Ok((
        nodes.lock().map_err(|_| Issue::Other("memory-lock"))?,
        files.lock().map_err(|_| Issue::Other("memory-lock"))?,
    ))
}
fn directory_info() -> Info {
    Info {
        kind: EntryKind::Directory,
        size: 0,
        modified: None,
    }
}
fn find(
    files: &BTreeMap<PathBuf, Arc<Vec<u8>>>,
    nodes: &BTreeMap<PathBuf, Node>,
    root: &Path,
    path: &Path,
) -> Option<Info> {
    if path == root {
        return Some(directory_info());
    }
    if let Some(v) = files.get(path) {
        return Some(Info {
            kind: EntryKind::File,
            size: v.len() as u64,
            modified: None,
        });
    }
    if let Some(v) = nodes.get(path) {
        return Some(Info {
            kind: v.kind,
            size: 0,
            modified: None,
        });
    }
    // Core's existing seed/save fixtures imply their parent directories.
    if files
        .range::<Path, _>((std::ops::Bound::Included(path), std::ops::Bound::Unbounded))
        .next()
        .is_some_and(|(p, _)| p.starts_with(path))
        || nodes
            .range::<Path, _>((std::ops::Bound::Included(path), std::ops::Bound::Unbounded))
            .next()
            .is_some_and(|(p, _)| p.starts_with(path))
    {
        return Some(directory_info());
    }
    None
}
pub(super) fn parents(
    files: &BTreeMap<PathBuf, Arc<Vec<u8>>>,
    nodes: &BTreeMap<PathBuf, Node>,
    root: &Path,
    path: &str,
) -> Result<()> {
    let mut current = root.to_path_buf();
    let parts = path
        .split('/')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>();
    for part in parts.iter().take(parts.len().saturating_sub(1)) {
        current.push(part);
        match find(files, nodes, root, &current).map(|i| i.kind) {
            Some(EntryKind::Directory) => {}
            Some(EntryKind::Link) => return Err(Issue::LinkInPath.into()),
            Some(_) => return Err(Issue::NotADirectory.into()),
            None => return Err(Issue::Missing.into()),
        }
    }
    Ok(())
}
pub(super) fn metadata(
    files: &MemoryFiles,
    nodes: &Nodes,
    root: &Root,
    path: &str,
    b: &mut Budget<'_>,
) -> Result<Info> {
    files::path(path)?;
    b.visit(path.len() + 1)?;
    let (nodes, files) = locks(files, nodes)?;
    let root_path = budgeted_root(root, b)?;
    let root = root_path.as_path();
    budgeted_parents(&files, &nodes, root, path, b)?;
    let at = join_path(root, std::iter::once(path.as_bytes()), b)?;
    find(&files, &nodes, root, &at).ok_or(Issue::Missing.into())
}
fn direct(
    files: &BTreeMap<PathBuf, Arc<Vec<u8>>>,
    nodes: &BTreeMap<PathBuf, Node>,
    root: &Path,
    dir: &Path,
    b: &mut Budget<'_>,
) -> Result<Vec<Item>> {
    if find(files, nodes, root, dir).ok_or(Issue::Missing)?.kind != EntryKind::Directory {
        return Err(Issue::NotADirectory.into());
    }
    let mut names: BTreeMap<Vec<u8>, Info> = BTreeMap::new();
    for key in files
        .range::<Path, _>((std::ops::Bound::Included(dir), std::ops::Bound::Unbounded))
        .map(|(p, _)| p)
        .take_while(|p| p.starts_with(dir))
        .chain(
            nodes
                .range::<Path, _>((std::ops::Bound::Included(dir), std::ops::Bound::Unbounded))
                .map(|(p, _)| p)
                .take_while(|p| p.starts_with(dir)),
        )
    {
        b.visit(1)?;
        let tail = key.strip_prefix(dir).map_err(|_| Issue::Denied)?;
        let Some(first) = tail.components().next() else {
            continue;
        };
        let bytes = first.as_os_str().as_bytes();
        if !names.contains_key(bytes) {
            b.entry()?;
            b.hold(1536)?;
            let name = b.copy(bytes)?;
            names.insert(
                name,
                find(
                    files,
                    nodes,
                    root,
                    &join_path(dir, std::iter::once(bytes), b)?,
                )
                .ok_or(Issue::Missing)?,
            );
        }
    }
    let mut out = Vec::new();
    for (name, info) in names {
        b.push(
            &mut out,
            Item {
                parent: Vec::new(),
                name,
                info,
                depth: 1,
            },
        )?;
    }
    Ok(out)
}
// Traversal carries borrowed namespace and output state without per-level allocation.
#[allow(clippy::too_many_arguments)]
fn walk(
    files: &BTreeMap<PathBuf, Arc<Vec<u8>>>,
    nodes: &BTreeMap<PathBuf, Node>,
    root: &Path,
    dir: &Path,
    depth: usize,
    parent: &mut Vec<Vec<u8>>,
    out: &mut Vec<Item>,
    b: &mut Budget<'_>,
) -> Result<()> {
    if depth == 0 {
        return Ok(());
    }
    let children = direct(files, nodes, root, dir, b)?;
    if parent.len() >= 128 && !children.is_empty() {
        return Err(Failure::Depth);
    }
    for mut item in children {
        item.parent = b.parent(parent)?;
        item.depth = parent.len() + 1;
        let next = if item.info.kind == EntryKind::Directory && depth > 1 {
            Some(b.copy(&item.name)?)
        } else {
            None
        };
        b.push(out, item)?;
        if let Some(name) = next {
            let path = join_path(dir, std::iter::once(name.as_slice()), b)?;
            b.push(parent, name)?;
            walk(files, nodes, root, &path, depth - 1, parent, out, b)?;
            parent.pop();
        }
    }
    Ok(())
}
pub(super) fn listing(
    files: &MemoryFiles,
    nodes: &Nodes,
    root: &Root,
    path: &str,
    depth: usize,
    b: &mut Budget<'_>,
) -> Result<Vec<Item>> {
    files::path(path)?;
    let (nodes, files) = locks(files, nodes)?;
    let root_path = budgeted_root(root, b)?;
    let root = root_path.as_path();
    budgeted_parents(&files, &nodes, root, path, b)?;
    let dir = join_path(root, std::iter::once(path.as_bytes()), b)?;
    if find(&files, &nodes, root, &dir).ok_or(Issue::Missing)?.kind != EntryKind::Directory {
        return Err(Issue::NotADirectory.into());
    }
    let mut out = Vec::new();
    walk(
        &files,
        &nodes,
        root,
        &dir,
        depth,
        &mut Vec::new(),
        &mut out,
        b,
    )?;
    Ok(out)
}
#[allow(clippy::too_many_arguments)]
pub(super) fn change(
    files: &MemoryFiles,
    nodes: &Nodes,
    root: &Root,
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
    b.visit(path.len() + 1)?;
    b.hold(path.len() + 128)?;
    let (mut nodes, mut files) = locks(files, nodes)?;
    let root_path = budgeted_root(root, b)?;
    let root = root_path.as_path();
    let at = join_path(root, std::iter::once(path.as_bytes()), b)?;
    let mut count = 0;
    if !matches!(action, Change::CreateParents) {
        budgeted_parents(&files, &nodes, root, path, b)?;
    }
    match action {
        Change::Create | Change::CreateParents => {
            let mut needed = Vec::new();
            for end in path
                .match_indices('/')
                .map(|(i, _)| i)
                .chain(std::iter::once(path.len()))
            {
                let current = join_path(root, std::iter::once(&path.as_bytes()[..end]), b)?;
                match find(&files, &nodes, root, &current) {
                    Some(info) if info.kind == EntryKind::Directory => {
                        if matches!(action, Change::Create) && current == at {
                            return Err(Issue::AlreadyExists.into());
                        }
                    }
                    Some(_) => return Err(Issue::AlreadyExists.into()),
                    None => {
                        b.entry()?;
                        b.hold(192)?;
                        b.push(&mut needed, current)?;
                    }
                }
            }
            for p in needed {
                nodes.insert(
                    p,
                    Node {
                        kind: EntryKind::Directory,
                    },
                );
                count += 1;
            }
        }
        Change::RemoveFile => {
            let info = find(&files, &nodes, root, &at).ok_or(Issue::Missing)?;
            if info.kind == EntryKind::Directory {
                return Err(Issue::IsADirectory.into());
            }
            b.entry()?;
            let roots = nodes.prepare_moves(&at, None, b)?;
            files.remove(&at);
            nodes.remove(&at);
            apply_moves(roots);
            count = 1;
        }
        Change::RemoveEmpty => {
            if find(&files, &nodes, root, &at).ok_or(Issue::Missing)?.kind != EntryKind::Directory {
                return Err(Issue::NotADirectory.into());
            }
            b.visit(1)?;
            let child = files
                .range::<Path, _>((
                    std::ops::Bound::Included(at.as_path()),
                    std::ops::Bound::Unbounded,
                ))
                .take_while(|(p, _)| p.starts_with(&at))
                .any(|(p, _)| p != &at)
                || nodes
                    .range::<Path, _>((
                        std::ops::Bound::Included(at.as_path()),
                        std::ops::Bound::Unbounded,
                    ))
                    .take_while(|(p, _)| p.starts_with(&at))
                    .any(|(p, _)| p != &at);
            if child {
                return Err(Issue::NotEmpty.into());
            }
            b.entry()?;
            let roots = nodes.prepare_moves(&at, None, b)?;
            nodes.remove(&at);
            apply_moves(roots);
            count = 1;
        }
        Change::RemoveTree => {
            if find(&files, &nodes, root, &at).ok_or(Issue::Missing)?.kind != EntryKind::Directory {
                return Err(Issue::NotADirectory.into());
            }
            let mut pending = Vec::new();
            walk(
                &files,
                &nodes,
                root,
                &at,
                usize::MAX,
                &mut Vec::new(),
                &mut pending,
                b,
            )?;
            b.entry()?;
            b.postorder(&mut pending)?;
            let mut paths = Vec::new();
            for item in &pending {
                let path = join_path(
                    &at,
                    item.parent
                        .iter()
                        .chain(std::iter::once(&item.name))
                        .map(|p| p.as_slice()),
                    b,
                )?;
                b.push(&mut paths, path)?;
            }
            let root_path = copy_path(&at, b)?;
            b.push(&mut paths, root_path)?;
            let mut roots = nodes.prepare_moves(&at, None, b)?;
            b.visit(paths.len().checked_mul(roots.len()).ok_or(Failure::Steps)?)?;
            for path in paths {
                b.visit(1).map_err(|e| files::partial(e, count))?;
                files.remove(&path);
                nodes.remove(&path);
                count += 1;
                for change in &mut roots {
                    if change.old == path {
                        *change.root.lock().unwrap_or_else(|e| e.into_inner()) = change.new.take();
                    }
                }
            }
        }
        Change::Move => {
            let dest = destination.ok_or(Issue::Denied)?;
            files::path(dest)?;
            if dest.is_empty() {
                return Err(Issue::Denied.into());
            }
            budgeted_parents(&files, &nodes, root, dest, b)?;
            let target = join_path(root, std::iter::once(dest.as_bytes()), b)?;
            if find(&files, &nodes, root, &target).is_some() {
                return Err(Issue::AlreadyExists.into());
            }
            let info = find(&files, &nodes, root, &at).ok_or(Issue::Missing)?;
            if info.kind == EntryKind::Directory && target.starts_with(&at) {
                return Err(Issue::Denied.into());
            }
            b.entry()?;
            let mut moving_files = Vec::new();
            let mut moving_nodes = Vec::new();
            for (p, data) in files
                .range::<Path, _>((
                    std::ops::Bound::Included(at.as_path()),
                    std::ops::Bound::Unbounded,
                ))
                .take_while(|(p, _)| p.starts_with(&at))
            {
                b.visit(1)?;
                b.hold(256)?;
                let old = copy_path(p, b)?;
                let new = join_path(
                    &target,
                    std::iter::once(p.strip_prefix(&at).unwrap().as_os_str().as_bytes()),
                    b,
                )?;
                b.push(&mut moving_files, (old, new, data.clone()))?;
            }
            for (p, node) in nodes
                .range::<Path, _>((
                    std::ops::Bound::Included(at.as_path()),
                    std::ops::Bound::Unbounded,
                ))
                .take_while(|(p, _)| p.starts_with(&at))
            {
                b.visit(1)?;
                b.hold(256)?;
                let old = copy_path(p, b)?;
                let new = join_path(
                    &target,
                    std::iter::once(p.strip_prefix(&at).unwrap().as_os_str().as_bytes()),
                    b,
                )?;
                b.push(&mut moving_nodes, (old, new, node.clone()))?;
            }
            let root_updates = nodes.prepare_moves(&at, Some(&target), b)?;
            b.visit(0)?;
            for (old, new, data) in moving_files {
                files.remove(&old);
                files.insert(new, data);
            }
            for (old, new, node) in moving_nodes {
                nodes.remove(&old);
                nodes.insert(new, node);
            }
            apply_moves(root_updates);
            count = 1;
        }
    }
    Ok(ChangeReceipt {
        path: path.to_owned(),
        entries: count,
        persistence: if persistence == Persistence::Durable {
            Persistence::Durable
        } else {
            Persistence::Written
        },
    })
}

pub(super) fn capture_root(
    nodes: &mut Tree,
    files: &MemoryFiles,
    root: &Root,
    sub: &str,
) -> Result<Root> {
    let original = current(root)?;
    let files = files.lock().map_err(|_| Issue::Other("memory-lock"))?;
    parents(&files, nodes, &original, sub)?;
    let target = original.join(sub);
    if find(&files, nodes, &original, &target)
        .ok_or(Issue::Missing)?
        .kind
        != EntryKind::Directory
    {
        return Err(Issue::NotADirectory.into());
    }
    Ok(nodes.root(target))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_names_and_raw_ancestors_survive_memory_walk_and_removal() {
        let mut host = Host::memory();
        let make = |kind, remove| Request {
            file_policy: Some(files::Policy {
                maximum_entries: 32,
                remove,
            }),
            provider: None,
            name: format!("{kind:?}"),
            kind,
            root: None,
            maximum: 1024,
            persistence: Persistence::Written,
        };
        let reads = host.grant(make(Kind::FileRead, false)).unwrap();
        let writes = host.grant(make(Kind::FileWrite, true)).unwrap();
        let raw = std::ffi::OsStr::from_bytes(b"\xff");
        let file = PathBuf::from("folder").join(raw).join("child");
        host.files
            .lock()
            .unwrap()
            .insert(file, Arc::new(b"keep".to_vec()));
        let c = transport::Cancellation::default();
        let budget = || Budget {
            maximum_entries: 32,
            maximum_bytes: 1 << 20,
            maximum_steps: 10000,
            entries: 0,
            bytes: 0,
            retained_metadata: 0,
            steps: 0,
            cancellation: &c,
            active: Vec::new(),
        };
        let rows = host
            .file_listing(reads, "folder", 2, &mut budget())
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, b"\xff");
        assert_eq!(rows[1].parent, vec![b"\xff".to_vec()]);
        let result = host
            .file_change(writes, "folder", None, Change::RemoveTree, &mut budget())
            .unwrap();
        assert_eq!(result.entries, 3);
        assert!(host.files.lock().unwrap().is_empty());
    }
}
