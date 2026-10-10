//! Directory operands derive authority from a checked row and exact flag role.
use super::*;

pub(super) fn directory_prefix(value: &str) -> bool {
    [
        "-L",
        "-F",
        "-isysroot",
        "-syslibroot",
        "--sysroot",
        "-resource-dir",
    ]
    .iter()
    .any(|prefix| value.starts_with(prefix))
}

impl Closure<'_> {
    pub(super) fn directory(
        &mut self,
        directory: &InventoryDirectory,
        prefix: Option<&str>,
        previous: Option<&Argument>,
        row: &CatalogRow,
        image: &TargetImage,
    ) -> Result<(), ConfigurationError> {
        let flag = match (prefix, previous) {
            (Some(value), _) => value,
            (None, Some(Argument::Literal(value))) => value,
            _ => {
                return Err(fail(
                    ConfigurationErrorKind::Shape,
                    "directory flag",
                    "directory operands follow their exact path-bearing option",
                ));
            }
        };
        let valid_flag = match (directory.role, prefix.is_some()) {
            (DirectoryRole::Resource, false) => flag == "-resource-dir",
            (DirectoryRole::Resource, true) => flag == "-resource-dir=",
            (DirectoryRole::Sysroot, false) => {
                matches!(flag, "-syslibroot" | "-isysroot" | "--sysroot")
            }
            (DirectoryRole::Sysroot, true) => flag == "--sysroot=",
            (DirectoryRole::LibrarySearch, _) => flag == "-L",
            (DirectoryRole::FrameworkSearch, _) => flag == "-F",
        };
        require(
            valid_flag,
            "directory flag",
            "directory roles agree with their exact option spelling",
        )?;
        require(
            self.permitted(&directory.inventory),
            "directory inventory",
            "directory inventory belongs to the selected row closure",
        )?;
        let data = self.data(&directory.inventory, &row.target, None)?;
        let valid_role = match directory.role {
            DirectoryRole::Resource => data.role == ToolDataRole::Resource,
            DirectoryRole::Sysroot => {
                data.role == ToolDataRole::Sysroot && directory.inventory == image.sysroot
            }
            DirectoryRole::LibrarySearch => {
                matches!(data.role, ToolDataRole::Library | ToolDataRole::Sysroot)
            }
            DirectoryRole::FrameworkSearch => {
                matches!(data.role, ToolDataRole::Framework | ToolDataRole::Sysroot)
            }
        };
        require(
            valid_role,
            "directory role",
            "directory operand agrees with the selected inventory role",
        )?;
        let search = matches!(
            directory.role,
            DirectoryRole::LibrarySearch | DirectoryRole::FrameworkSearch
        );
        let retained_absence = search
            && data
                .searches
                .binary_search_by(|s| s.directory.cmp(&directory.path))
                .is_ok();
        require(
            namespace::directory(data, &directory.path)
                || (directory.path.is_empty()
                    && matches!(
                        directory.role,
                        DirectoryRole::Resource | DirectoryRole::Sysroot
                    ))
                || retained_absence,
            "directory membership",
            "directory has canonical members, a checked directory alias or a sealed empty namespace",
        )
    }
    pub(super) fn search_authority(
        &self,
        settings: &ProfileSettings,
        tool: &NativeTool,
        ledger: &mut Ledger,
    ) -> Result<(), ConfigurationError> {
        pub(super) fn directory(argument: &Argument) -> Option<&InventoryDirectory> {
            match argument {
                Argument::InventoryDirectory(v)
                | Argument::PrefixedDirectory { directory: v, .. } => Some(v),
                _ => None,
            }
        }
        let before = ledger.used();
        let arguments = || {
            settings
                .driver_commands
                .iter()
                .flat_map(|s| &s.commands)
                .flat_map(|c| &c.arguments)
        };
        let mut count = 0usize;
        for argument in arguments() {
            ledger.namespace_work(1)?;
            count += usize::from(directory(argument).is_some());
        }
        let mut selected = ledger.vector(count)?;
        for value in arguments().filter_map(directory) {
            selected.push((&value.inventory, value.path.as_str(), value.role));
        }
        selected.sort_unstable();
        selected.dedup();
        let loader = tool
            .data
            .iter()
            .find(|entry| entry.key == "loader")
            .map(|entry| &entry.inventory);
        for (index, record) in self.catalog.records.iter().enumerate() {
            let ObjectRecord::ToolData(data) = record else {
                continue;
            };
            if !self.row_objects[index] {
                continue;
            }
            let identity = &self.catalog.record.objects[index].digest;
            for search in &data.searches {
                ledger.namespace_work(search.directory.len() + 1)?;
                // row() has checked the exact platform policy and its file mirror.
                if data.role == ToolDataRole::Loader && loader == Some(identity) {
                    continue;
                }
                let role = if matches!(search.query, SearchQuery::Framework(_)) {
                    DirectoryRole::FrameworkSearch
                } else {
                    DirectoryRole::LibrarySearch
                };
                let explicit = selected
                    .binary_search(&(identity, search.directory.as_str(), role))
                    .is_ok();
                let mut sysroot = false;
                for end in std::iter::once(0)
                    .chain(search.directory.match_indices('/').map(|(i, _)| i))
                    .chain(std::iter::once(search.directory.len()))
                {
                    ledger.namespace_work(end + 1)?;
                    sysroot |= selected
                        .binary_search(&(
                            identity,
                            &search.directory[..end],
                            DirectoryRole::Sysroot,
                        ))
                        .is_ok();
                }
                require(
                    explicit || sysroot,
                    "search authority",
                    "every search belongs to an explicit matching directory operand or contained sysroot",
                )?;
            }
        }
        drop(selected);
        ledger.release(ledger.used() - before);
        Ok(())
    }
}
