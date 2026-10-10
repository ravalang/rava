//! The selected platform loader supplies its bounded policy search authority.
use super::*;

pub const CACHE_DIRECTORY: &str = "System/Volumes/Preboot/Cryptexes/OS/System/Library/dyld";
pub const CACHE_BASE: &str = "dyld_shared_cache_arm64e";

pub fn cache_name(name: &str) -> bool {
    let Some(tail) = name.strip_prefix(CACHE_BASE) else {
        return false;
    };
    if matches!(tail, "" | ".atlas" | ".map") {
        return true;
    }
    let Some(tail) = tail.strip_prefix('.') else {
        return false;
    };
    let bytes = tail.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && &bytes[..2] != b"00"
        && matches!(
            &tail[2..],
            "" | ".dylddata" | ".dyldreadonly" | ".dyldlinkedit"
        )
}

pub(super) fn policy(
    data: &ToolData,
    image: &TargetImage,
    selected: &Digest,
    ledger: &mut Ledger,
) -> Result<(), ConfigurationError> {
    if image.target == "aarch64-unknown-linux-gnu" {
        return require(
            data.searches.len() == 2
                && data
                    .searches
                    .iter()
                    .zip(["ld.so.cache", "ld.so.preload"])
                    .all(|(search, name)| {
                        search.directory == "etc"
                            && matches!(&search.query, SearchQuery::File(value) if value == name)
                            && (name == "ld.so.cache" || search.candidates.is_empty())
                    }),
            "loader policy",
            "Linux loader retains its exact cache and absent preload searches",
        );
    }
    let absence = image
        .prerequisites
        .iter()
        .find(|p| p.key == "loader-absence");
    if let Some(absence) = absence {
        require(
            absence.kind == ToolDataRole::Loader && &absence.inventory == selected,
            "loader absence",
            "absent load candidates bind the selected loader inventory",
        )?;
        for name in &absence.names {
            ledger.namespace_work(name.len())?;
            require(
                name.len() <= 4096
                    && name.starts_with('/')
                    && !name.contains(['\\', '\0'])
                    && !name.chars().any(char::is_control)
                    && name[1..].split('/').count() <= 128
                    && name[1..].split('/').all(|p| !matches!(p, "" | "." | "..")),
                "loader absence",
                "absent load candidates have bounded absolute inventory paths",
            )?;
        }
    }
    let names = absence.map_or(&[][..], |p| p.names.as_slice());
    // Canonical distinct ordering plus the complete 399-name universe proves
    // that each supported present or absent family member has exactly one row.
    require(
        data.searches.len() == 399 + names.len(),
        "loader policy",
        "macOS loader seals all supported shared-cache family queries",
    )?;
    let mut cache_queries = 0;
    for search in &data.searches {
        ledger.namespace_work(search.directory.len() + 1)?;
        let valid = if let SearchQuery::File(name) = &search.query {
            ledger.namespace_work(name.len())?;
            if search.directory == CACHE_DIRECTORY && cache_name(name) {
                cache_queries += 1;
                (name != CACHE_BASE || search.candidates.len() == 1)
                    && search
                        .candidates
                        .iter()
                        .all(|path| namespace::file(data, path))
            } else {
                // Compare against the absolute-name table without building a path.
                // Its canonical order and distinct query rows make this a bijection.
                let mut cost = 0;
                let joined = names
                    .binary_search_by(|path| {
                        cost += path.len() + search.directory.len() + name.len() + 2;
                        path.bytes().skip(1).cmp(
                            search
                                .directory
                                .bytes()
                                .chain((!search.directory.is_empty()).then_some(b'/'))
                                .chain(name.bytes()),
                        )
                    })
                    .is_ok();
                ledger.namespace_work(cost)?;
                joined && search.candidates.is_empty()
            }
        } else {
            false
        };
        require(
            valid,
            "loader policy",
            "macOS cache queries use the selected directory and regular family files",
        )?;
    }
    require(
        cache_queries == 399,
        "loader policy",
        "macOS loader seals the complete cache family alongside named absent candidates",
    )?;
    for file in &data.files {
        ledger.namespace_work(file.path.len())?;
        if let Some(name) = file
            .path
            .strip_prefix(CACHE_DIRECTORY)
            .and_then(|p| p.strip_prefix('/'))
        {
            require(
                !name.starts_with(CACHE_BASE) || cache_name(name),
                "loader policy",
                "macOS cache files belong to the supported family",
            )?;
        }
    }
    Ok(())
}
