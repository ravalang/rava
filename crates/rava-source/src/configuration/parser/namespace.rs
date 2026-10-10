//! Namespace records use the same pre-admitted owned record ledger as files.
use super::*;

impl Parser<'_> {
    fn namespace_count(&mut self, count: usize) -> Result<(), ConfigurationError> {
        *self.file_count = self.file_count.saturating_add(count);
        bound("inventory namespace records", MAX_FILES, *self.file_count)
    }
    pub(super) fn aliases(
        &mut self,
        value: Value<'_>,
    ) -> Result<Vec<InventoryAlias>, ConfigurationError> {
        self.namespace_count(value.count())?;
        let aliases = self.array(value, MAX_FILES, |p, v| {
            fields(v, &["kind", "path", "target"])?;
            let name = p.text(v, "path")?;
            let target = p.text(v, "target")?;
            path(&name, false)?;
            path(&target, false)?;
            let kind = match word(field(v, "kind")?)? {
                "file" => AliasKind::File,
                "directory" => AliasKind::Directory,
                _ => {
                    return Err(fail(
                        ConfigurationErrorKind::Shape,
                        "alias kind",
                        "expected file or directory alias",
                    ));
                }
            };
            Ok(InventoryAlias {
                path: name,
                target,
                kind,
            })
        })?;
        ordered(&aliases, |v| v.path.as_str())?;
        Ok(aliases)
    }
    fn query(&mut self, value: Value<'_>) -> Result<SearchQuery, ConfigurationError> {
        require(
            value.count() == 1,
            "search query",
            "a query has one tagged name",
        )?;
        for tag in ["file", "framework", "library"] {
            if let Ok(value) = value.field(tag) {
                let name = self.ledger.text(value, "query name")?;
                require(
                    !name.is_empty()
                        && name.len() <= 255
                        && !name.contains(['/', '\\', '\0'])
                        && !matches!(name.as_str(), "." | ".."),
                    "query name",
                    "query names are bounded single path components",
                )?;
                return Ok(match tag {
                    "file" => SearchQuery::File(name),
                    "framework" => SearchQuery::Framework(name),
                    _ => SearchQuery::Library(name),
                });
            }
        }
        Err(fail(
            ConfigurationErrorKind::Shape,
            "search query",
            "expected file, framework or library query",
        ))
    }
    pub(super) fn searches(
        &mut self,
        value: Value<'_>,
    ) -> Result<Vec<InventorySearch>, ConfigurationError> {
        self.namespace_count(value.count())?;
        let searches = self.array(value, MAX_FILES, |p, v| {
            fields(v, &["candidates", "directory", "query"])?;
            let directory = p.text(v, "directory")?;
            path(&directory, true)?;
            let query = p.query(field(v, "query")?)?;
            let candidates = field(v, "candidates")?;
            p.namespace_count(candidates.count())?;
            let candidates = p.array(candidates, MAX_FILES, |p, v| {
                let name = p.ledger.text(v, "candidate")?;
                path(&name, false)?;
                Ok(name)
            })?;
            ordered(&candidates, |v| v.as_str())?;
            Ok(InventorySearch {
                directory,
                query,
                candidates,
            })
        })?;
        for pair in searches.windows(2) {
            require(
                pair[0].directory <= pair[1].directory,
                "search order",
                "search rows use sorted directory and canonical query order",
            )?;
            if pair[0].directory == pair[1].directory {
                let before = self.ledger.used();
                let left = self.ledger.encode(&pair[0].query)?;
                let right = self.ledger.encode(&pair[1].query)?;
                require(
                    left < right,
                    "search order",
                    "search queries are distinct and canonically sorted",
                )?;
                drop((left, right));
                self.ledger.release(self.ledger.used() - before);
            }
        }
        Ok(searches)
    }
    pub(super) fn inventory_directory(
        &mut self,
        value: Value<'_>,
    ) -> Result<InventoryDirectory, ConfigurationError> {
        let name = self.text(value, "path")?;
        path(&name, true)?;
        let role = match word(field(value, "role")?)? {
            "resource" => DirectoryRole::Resource,
            "sysroot" => DirectoryRole::Sysroot,
            "library-search" => DirectoryRole::LibrarySearch,
            "framework-search" => DirectoryRole::FrameworkSearch,
            _ => {
                return Err(fail(
                    ConfigurationErrorKind::Shape,
                    "directory role",
                    "unknown native directory role",
                ));
            }
        };
        Ok(InventoryDirectory {
            inventory: self.digest(value, "inventory")?,
            path: name,
            role,
        })
    }
}
