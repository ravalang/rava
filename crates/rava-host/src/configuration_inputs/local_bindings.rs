//! Pure admission of the local binding record emitted by catalog publication.
use super::{
    CheckedToolchainCatalog, Digest, LoadError, MAX_OBJECTS, MAX_PATH, ObjectKind, ObjectLocation,
    ObjectLocations, limit,
    native_plan::{NativeLocation, NativeLocations},
};
use rava_source::{
    configuration::MAX_CONFIGURATION_BYTES,
    package_identity::{
        InputError,
        document::{Document, DocumentBudget, Value},
    },
};
use std::{
    mem::size_of,
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_REPORTS: usize = 64;

/// Location records retain their caller's explicit catalog selection.
pub struct LocalBindings {
    catalog: Digest,
    objects: ObjectLocations,
    native: NativeLocations,
    reports: Vec<PathBuf>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
impl LocalBindings {
    /// Input bytes and expected digest are already admitted by the caller.
    pub fn read(
        bytes: &[u8],
        expected_catalog: &Digest,
        remaining_metadata: usize,
    ) -> Result<Self, LoadError> {
        super::check_limit("local binding document bytes", MAX_BYTES, bytes.len())?;
        let mut memory = Memory {
            bytes: 0,
            peak: 0,
            maximum: remaining_metadata.min(MAX_CONFIGURATION_BYTES),
        };
        memory.add(size_of::<Self>())?;
        let parsed = Document::parse(bytes, &mut memory);
        let document = decoded(parsed, &memory)?;
        let root = document.root();
        decoded(
            root.fields(&[
                "catalog",
                "inventories",
                "objects",
                "reports",
                "schema",
                "version",
            ]),
            &memory,
        )?;
        if word(root, "schema")? != "rava.local-catalog-bindings"
            || decoded(field(root, "version")?.number(), &memory)? != 1
        {
            return Err(LoadError::Invalid(
                "unsupported local catalog binding schema or version",
            ));
        }
        if word(root, "catalog")? != expected_catalog.as_str() {
            return Err(LoadError::Invalid(
                "local bindings differ from the explicitly selected catalog",
            ));
        }
        let catalog = digest(field(root, "catalog")?, &mut memory)?;
        let values = field(root, "objects")?;
        let values = decoded(values.array(), &memory)?;
        let count = field(root, "objects")?.count();
        super::check_limit("local object locations", MAX_OBJECTS, count)?;
        let mut objects: Vec<ObjectLocation> = memory.vector(count)?;
        for value in values {
            decoded(value.fields(&["digest", "file"]), &memory)?;
            let digest = digest(field(value, "digest")?, &mut memory)?;
            if objects
                .last()
                .is_some_and(|previous| previous.digest >= digest)
            {
                return Err(LoadError::Invalid(
                    "local object locations require distinct sorted digests",
                ));
            }
            let path = path(field(value, "file")?, false, &mut memory)?;
            objects.push(ObjectLocation { digest, path });
        }
        let values = field(root, "inventories")?;
        let count = values.count();
        let values = decoded(values.array(), &memory)?;
        super::check_limit("local physical inventory roots", MAX_OBJECTS, count)?;
        let mut native: Vec<NativeLocation> = memory.vector(count)?;
        for value in values {
            decoded(value.fields(&["inventory", "root"]), &memory)?;
            let inventory = digest(field(value, "inventory")?, &mut memory)?;
            if native
                .last()
                .is_some_and(|previous| previous.inventory >= inventory)
            {
                return Err(LoadError::Invalid(
                    "local inventory roots require distinct sorted digests",
                ));
            }
            let root = path(field(value, "root")?, true, &mut memory)?;
            native.push(NativeLocation { inventory, root });
        }
        let values = field(root, "reports")?;
        let count = values.count();
        let values = decoded(values.array(), &memory)?;
        super::check_limit("local qualification reports", MAX_REPORTS, count)?;
        if count == 0 {
            return Err(LoadError::Invalid(
                "local bindings require at least one qualification report",
            ));
        }
        let mut reports: Vec<PathBuf> = memory.vector(count)?;
        for value in values {
            let path = path(value, true, &mut memory)?;
            if reports.last().is_some_and(|previous| previous >= &path) {
                return Err(LoadError::Invalid(
                    "local report paths require distinct sorted values",
                ));
            }
            reports.push(path);
        }
        let parser_bytes = document.charge();
        drop(document);
        memory.bytes = memory
            .bytes
            .checked_sub(parser_bytes)
            .expect("admitted parser index");
        Ok(Self {
            catalog,
            objects: ObjectLocations::from_rows(objects),
            native: NativeLocations::from_rows(native),
            reports,
            metadata_bytes: memory.bytes,
            peak_metadata_bytes: memory.peak,
        })
    }

    pub fn catalog_digest(&self) -> &Digest {
        &self.catalog
    }
    /// The existing catalog loader verifies this complete set before object reads.
    pub fn object_locations(&self) -> &ObjectLocations {
        &self.objects
    }
    pub fn reports(&self) -> &[PathBuf] {
        &self.reports
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }

    pub fn validate_catalog(&self, catalog: &CheckedToolchainCatalog) -> Result<(), LoadError> {
        if self.catalog != *catalog.digest() {
            return Err(LoadError::Invalid(
                "local bindings name another admitted catalog",
            ));
        }
        let objects = &catalog.record().objects;
        if objects.len() != self.objects.rows().len()
            || !objects
                .iter()
                .zip(self.objects.rows())
                .all(|(object, location)| object.digest == location.digest)
        {
            return Err(LoadError::Invalid(
                "local object locations must cover the complete admitted catalog",
            ));
        }
        let physical = || {
            objects.iter().filter(|object| {
                matches!(
                    object.kind,
                    ObjectKind::Artifact | ObjectKind::NativeTool | ObjectKind::ToolData
                )
            })
        };
        if physical().count() != self.native.rows().len()
            || !physical()
                .zip(self.native.rows())
                .all(|(object, location)| object.digest == location.inventory)
        {
            return Err(LoadError::Invalid(
                "local inventory roots must cover exactly the physical catalog objects",
            ));
        }
        Ok(())
    }
    pub fn native_locations(
        &self,
        catalog: &CheckedToolchainCatalog,
    ) -> Result<&NativeLocations, LoadError> {
        self.validate_catalog(catalog)?;
        Ok(&self.native)
    }
}

struct Memory {
    bytes: usize,
    peak: usize,
    maximum: usize,
}
impl Memory {
    fn add(&mut self, bytes: usize) -> Result<(), LoadError> {
        let total = self.bytes.saturating_add(bytes);
        self.peak = self.peak.max(total);
        if total > self.maximum {
            return Err(limit("local binding metadata bytes", self.maximum, total));
        }
        self.bytes = total;
        Ok(())
    }
    fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, LoadError> {
        self.add(count.saturating_mul(size_of::<T>()))?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(count)
            .map_err(|_| LoadError::Invalid("local binding storage could not be reserved"))?;
        self.add(
            result
                .capacity()
                .saturating_sub(count)
                .saturating_mul(size_of::<T>()),
        )?;
        Ok(result)
    }
}
impl DocumentBudget for Memory {
    fn reserve_document(&mut self, bytes: usize) -> Result<(), InputError> {
        self.add(bytes)
            .map_err(|_| InputError("local binding metadata exceeds its allowance"))
    }
}
fn decoded<T>(result: Result<T, InputError>, memory: &Memory) -> Result<T, LoadError> {
    result.map_err(|error| {
        if memory.peak > memory.maximum {
            limit("local binding metadata bytes", memory.maximum, memory.peak)
        } else {
            LoadError::Invalid(error.0)
        }
    })
}
fn field<'a>(value: Value<'a>, name: &str) -> Result<Value<'a>, LoadError> {
    value
        .field(name)
        .map_err(|error| LoadError::Invalid(error.0))
}
fn word<'a>(value: Value<'a>, name: &str) -> Result<&'a str, LoadError> {
    field(value, name)?
        .ascii()
        .map_err(|error| LoadError::Invalid(error.0))
}
fn digest(value: Value<'_>, memory: &mut Memory) -> Result<Digest, LoadError> {
    let word = decoded(value.ascii(), memory)?;
    if word.len() != 64
        || !word
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(LoadError::Invalid(
            "local inventory identity requires lowercase SHA-256",
        ));
    }
    let text = value.text(memory);
    Digest::try_from(decoded(text, memory)?).map_err(|error| LoadError::Invalid(error.0))
}
fn path(value: Value<'_>, root: bool, memory: &mut Memory) -> Result<PathBuf, LoadError> {
    let length = decoded(value.text_len(), memory)?;
    super::check_limit("local binding path bytes", MAX_PATH, length)?;
    let text = value.text(memory);
    let text = decoded(text, memory)?;
    if !text.starts_with('/')
        || text.contains(['\0', '\\'])
        || text[1..].split('/').count() > 128
        || (!(root && text == "/")
            && text[1..]
                .split('/')
                .any(|part| matches!(part, "" | "." | "..")))
    {
        return Err(LoadError::Invalid(
            "local binding paths require absolute ordinary components",
        ));
    }
    let capacity = text.capacity();
    let result = PathBuf::from(text);
    memory.add(result.capacity().saturating_sub(capacity))?;
    debug_assert!(Path::new(&result).is_absolute());
    Ok(result)
}

#[cfg(test)]
mod tests;
