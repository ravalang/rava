use super::*;

impl Pass<'_, '_> {
    pub(super) fn searches(&mut self, data: &ToolData) -> Result<(), LoadError> {
        let mut start = 0;
        while start < data.searches.len() {
            let mut end = start + 1;
            while end < data.searches.len() {
                self.work.charge(
                    data.searches[start].directory.len() + data.searches[end].directory.len() + 1,
                )?;
                if data.searches[end].directory != data.searches[start].directory {
                    break;
                }
                end += 1;
            }
            self.search_group(data, &data.searches[start..end], &mut || {})?;
            start = end;
        }
        Ok(())
    }
    pub(super) fn search_group(
        &mut self,
        data: &ToolData,
        searches: &[InventorySearch],
        after_enumeration: &mut impl FnMut(),
    ) -> Result<(), LoadError> {
        let logical = searches[0].directory.as_str();
        let resolved = self.resolve(logical)?;
        if resolved.kind.is_none() {
            self.work.charge(searches.len())?;
            if searches.iter().any(|row| !row.candidates.is_empty()) {
                return Err(LoadError::InputsMissing);
            }
            self.release(resolved);
            return Ok(());
        }
        if resolved.kind != Some(EntryKind::Directory) {
            return Err(LoadError::Changed);
        }
        let directory = self.directory(&resolved.path)?;
        let before = FileIdentity::new(&directory.metadata().map_err(io_error)?);
        let count = searches.iter().try_fold(0usize, |total, row| {
            self.work.charge(row.candidates.len() + 1)?;
            let count = total.saturating_add(row.candidates.len());
            check_limit("native search candidate count", MAX_FILES, count)?;
            Ok::<_, LoadError>(count)
        })?;
        let mut seen = vector::<u8>(count, self.ledger)?;
        seen.resize(count, 0);
        let cache = data.role == ToolDataRole::Loader
            && data.target == "aarch64-apple-darwin"
            && logical == MACOS_CACHE_DIRECTORY;
        let mut failure = None;
        let mut entries = 0;
        let enumeration = directory.visit_names(MAX_OBSERVATIONS, |name| {
            entries += 1;
            let result = (|| -> Result<(), LoadError> {
                let bytes = name.as_bytes();
                self.work.charge(bytes.len() + 1)?;
                if cache
                    && bytes.starts_with(MACOS_CACHE_PREFIX.as_bytes())
                    && !std::str::from_utf8(bytes).is_ok_and(supported_macos_cache_name)
                {
                    return Err(LoadError::Changed);
                }
                let mut offset = 0;
                for search in searches {
                    self.work
                        .charge(bytes.len() + query_name(&search.query).len() + 1)?;
                    if matches(&search.query, bytes) {
                        let name = name.to_str().ok_or(LoadError::Invalid(
                            "matching native search candidate requires UTF-8",
                        ))?;
                        let index =
                            candidate(search, name, self.work)?.ok_or(LoadError::Changed)?;
                        if seen[offset + index] != 0 {
                            return Err(LoadError::Changed);
                        }
                        seen[offset + index] = 1;
                        self.candidate(data, search, &search.candidates[index])?;
                    }
                    offset += search.candidates.len();
                }
                Ok(())
            })();
            if let Err(error) = result {
                failure = Some(error);
                Err(io::Error::other("native namespace observation failed"))
            } else {
                Ok(())
            }
        });
        if let Some(error) = failure {
            return Err(error);
        }
        if let Err(error) = enumeration {
            if entries == MAX_OBSERVATIONS && error.kind() == io::ErrorKind::InvalidInput {
                return Err(super::super::super::limit(
                    "native directory entries",
                    MAX_OBSERVATIONS,
                    MAX_OBSERVATIONS + 1,
                ));
            }
            return Err(io_error(error));
        }
        after_enumeration();
        if seen.contains(&0)
            || FileIdentity::new(&directory.metadata().map_err(io_error)?) != before
        {
            return Err(LoadError::Changed);
        }
        self.reopened(&resolved.path, &directory)?;
        self.ledger.release(seen.capacity());
        self.release(resolved);
        Ok(())
    }
    fn candidate(
        &mut self,
        data: &ToolData,
        search: &InventorySearch,
        name: &str,
    ) -> Result<(), LoadError> {
        let mut low = 0;
        let mut high = data.aliases.len();
        let mut target = name;
        while low < high {
            let mid = low + (high - low) / 2;
            let alias = &data.aliases[mid];
            self.work.charge(alias.path.len() + name.len() + 1)?;
            match alias.path.as_str().cmp(name) {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => {
                    target = &alias.target;
                    break;
                }
            }
        }
        let resolved = self.resolve(name)?;
        let kind = if matches!(search.query, SearchQuery::Framework(_)) {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        if resolved.kind != Some(kind) || resolved.path != target {
            return Err(LoadError::Changed);
        }
        self.release(resolved);
        Ok(())
    }
}
fn query_name(query: &SearchQuery) -> &str {
    match query {
        SearchQuery::File(name) | SearchQuery::Library(name) | SearchQuery::Framework(name) => name,
    }
}
pub(super) fn matches(query: &SearchQuery, name: &[u8]) -> bool {
    match query {
        SearchQuery::File(value) => name == value.as_bytes(),
        SearchQuery::Framework(value) => name.strip_suffix(b".framework") == Some(value.as_bytes()),
        SearchQuery::Library(value) => name
            .strip_prefix(b"lib")
            .and_then(|s| s.strip_prefix(value.as_bytes()))
            .is_some_and(|tail| tail.starts_with(b".") && tail.len() > 1),
    }
}
fn candidate(
    search: &InventorySearch,
    name: &str,
    work: &mut Work,
) -> Result<Option<usize>, LoadError> {
    let mut low = 0;
    let mut high = search.candidates.len();
    while low < high {
        let mid = low + (high - low) / 2;
        let row = &search.candidates[mid];
        work.charge(row.len() + search.directory.len() + name.len() + 1)?;
        let order = row.bytes().cmp(
            search
                .directory
                .bytes()
                .chain((!search.directory.is_empty()).then_some(b'/'))
                .chain(name.bytes()),
        );
        match order {
            Ordering::Less => low = mid + 1,
            Ordering::Greater => high = mid,
            Ordering::Equal => return Ok(Some(mid)),
        }
    }
    Ok(None)
}
