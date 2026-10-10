//! Bounded relationships inside a canonical tool-data namespace.
use super::{admission::*, *};

pub(super) fn file(data: &ToolData, name: &str) -> bool {
    data.files
        .binary_search_by(|v| v.path.as_str().cmp(name))
        .is_ok()
}
fn alias<'a>(data: &'a ToolData, name: &str) -> Option<&'a InventoryAlias> {
    data.aliases
        .binary_search_by(|v| v.path.as_str().cmp(name))
        .ok()
        .map(|i| &data.aliases[i])
}
fn below(name: &str, directory: &str) -> bool {
    directory.is_empty()
        || name
            .strip_prefix(directory)
            .is_some_and(|tail| tail.starts_with('/'))
}
// Compare against the borrowed concatenation directory + "/" without a buffer.
fn before_children(name: &str, directory: &str) -> bool {
    let n = name.len().min(directory.len());
    match name.as_bytes()[..n].cmp(&directory.as_bytes()[..n]) {
        std::cmp::Ordering::Less => true,
        std::cmp::Ordering::Greater => false,
        std::cmp::Ordering::Equal => {
            name.len() <= directory.len() || name.as_bytes()[directory.len()] < b'/'
        }
    }
}
pub(super) fn canonical_directory(data: &ToolData, directory: &str) -> bool {
    if directory.is_empty() {
        return !data.files.is_empty();
    }
    let index = data
        .files
        .partition_point(|v| before_children(&v.path, directory));
    data.files
        .get(index)
        .is_some_and(|v| below(&v.path, directory))
}
pub(super) fn directory(data: &ToolData, name: &str) -> bool {
    canonical_directory(data, name)
        || alias(data, name).is_some_and(|v| v.kind == AliasKind::Directory)
}
pub(super) fn input_file(data: &ToolData, name: &str) -> bool {
    file(data, name) || alias(data, name).is_some_and(|v| v.kind == AliasKind::File)
}
fn canonical_path(
    data: &ToolData,
    name: &str,
    ledger: &mut Ledger,
) -> Result<bool, ConfigurationError> {
    // Canonical targets/files contain no alias component. Logical aliases may
    // themselves be nested, while every target points directly into real files.
    for end in name
        .match_indices('/')
        .map(|(i, _)| i)
        .chain(std::iter::once(name.len()))
    {
        ledger.namespace_work(end)?;
        if alias(data, &name[..end]).is_some() {
            return Ok(false);
        }
    }
    Ok(true)
}
fn component<'a>(name: &'a str, directory: &str) -> Option<(&'a str, &'a str)> {
    let tail = if directory.is_empty() {
        name
    } else {
        name.strip_prefix(directory)?.strip_prefix('/')?
    };
    let first = tail.split('/').next()?;
    let end = name.len() - tail.len() + first.len();
    Some((first, &name[..end]))
}
fn matches(query: &SearchQuery, name: &str) -> bool {
    match query {
        SearchQuery::File(value) => name == value,
        SearchQuery::Framework(value) => name.strip_suffix(".framework") == Some(value.as_str()),
        SearchQuery::Library(value) => name
            .strip_prefix("lib")
            .and_then(|s| s.strip_prefix(value.as_str()))
            .is_some_and(|s| s.starts_with('.') && s.len() > 1),
    }
}
fn query_length(query: &SearchQuery) -> usize {
    match query {
        SearchQuery::File(v) | SearchQuery::Framework(v) | SearchQuery::Library(v) => v.len(),
    }
}
fn known_candidate(
    search: &InventorySearch,
    name: &str,
    ledger: &mut Ledger,
) -> Result<(), ConfigurationError> {
    ledger.namespace_work(
        name.len()
            .saturating_add(search.directory.len())
            .saturating_add(query_length(&search.query)),
    )?;
    let Some((first, direct)) = component(name, &search.directory) else {
        return Ok(());
    };
    if matches(&search.query, first) {
        require(
            matches!(search.query, SearchQuery::Framework(_)) || name == direct,
            "search candidate",
            "library and file query candidates are regular files or file aliases",
        )?;
        require(
            search
                .candidates
                .binary_search_by(|v| v.as_str().cmp(direct))
                .is_ok(),
            "search candidates",
            "the search seals every matching inventoried candidate",
        )?;
    }
    Ok(())
}
pub(super) fn validate(data: &ToolData, ledger: &mut Ledger) -> Result<(), ConfigurationError> {
    for value in &data.files {
        require(
            canonical_path(data, &value.path, ledger)? && !canonical_directory(data, &value.path),
            "inventory file",
            "canonical files have distinct regular paths outside alias components",
        )?;
    }
    for value in &data.aliases {
        for (end, _) in value.path.match_indices('/') {
            ledger.namespace_work(end)?;
            require(
                !file(data, &value.path[..end])
                    && !alias(data, &value.path[..end]).is_some_and(|a| a.kind == AliasKind::File),
                "alias path",
                "alias ancestors are directories",
            )?;
        }
        require(
            !file(data, &value.path) && !canonical_directory(data, &value.path),
            "alias path",
            "aliases have distinct logical paths outside canonical file paths",
        )?;
        require(
            canonical_path(data, &value.target, ledger)?,
            "alias target",
            "alias targets name canonical inventory paths directly",
        )?;
        require(
            match value.kind {
                AliasKind::File => file(data, &value.target),
                AliasKind::Directory => canonical_directory(data, &value.target),
            },
            "alias target",
            "alias targets have the declared canonical file or directory kind",
        )?;
    }
    require(
        !data.files.is_empty()
            || matches!(data.role, ToolDataRole::Resource | ToolDataRole::Sysroot)
            || (matches!(data.role, ToolDataRole::Library | ToolDataRole::Framework)
                && !data.searches.is_empty()
                && data.aliases.is_empty()
                && data.searches.iter().all(|v| v.candidates.is_empty())),
        "files",
        "required data contains files or a sealed empty search namespace",
    )?;
    for search in &data.searches {
        require(
            matches!(
                (&search.query, data.role),
                (_, ToolDataRole::Sysroot)
                    | (
                        SearchQuery::File(_) | SearchQuery::Library(_),
                        ToolDataRole::Library
                    )
                    | (SearchQuery::File(_), ToolDataRole::Loader)
                    | (SearchQuery::Framework(_), ToolDataRole::Framework)
            ),
            "search role",
            "search query matches its tool-data role",
        )?;
        for candidate in &search.candidates {
            ledger.namespace_work(
                candidate
                    .len()
                    .saturating_add(search.directory.len())
                    .saturating_add(query_length(&search.query)),
            )?;
            let selected = component(candidate, &search.directory)
                .is_some_and(|(name, direct)| direct == candidate && matches(&search.query, name));
            require(
                selected,
                "search candidate",
                "candidate names one direct entry matching the query",
            )?;
            require(
                if matches!(search.query, SearchQuery::Framework(_)) {
                    directory(data, candidate)
                } else {
                    input_file(data, candidate)
                },
                "search candidate",
                "candidate has its declared inventoried file or framework kind",
            )?;
        }
        for value in &data.files {
            known_candidate(search, &value.path, ledger)?;
        }
        for value in &data.aliases {
            known_candidate(search, &value.path, ledger)?;
        }
    }
    Ok(())
}
