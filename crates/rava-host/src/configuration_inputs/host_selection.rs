//! Explicit host approval and provisioned locations shared by command entry points.
use super::*;
use rava_source::{
    configuration::{ApprovedCatalogRow, BuildProfile, MAX_CONFIGURATION_BYTES},
    package_identity::{
        InputError,
        document::{Document, DocumentBudget, Value},
    },
};

pub const MAX_BYTES: usize = 64 * 1024;

#[derive(Debug)]
pub struct HostSelection {
    approval: HostCatalogSelection,
    catalog_file: PathBuf,
    bindings_file: PathBuf,
    input_store: PathBuf,
    target: String,
    profile: BuildProfile,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}

impl HostSelection {
    /// The caller retains the borrowed document bytes in its input allowance.
    pub fn read(bytes: &[u8], remaining: usize) -> Result<Self, LoadError> {
        check_limit("host selection document bytes", MAX_BYTES, bytes.len())?;
        let mut memory = Memory {
            used: 0,
            peak: 0,
            maximum: remaining.min(MAX_CONFIGURATION_BYTES),
        };
        let workspace = size_of::<Memory>()
            + size_of::<Document<'_>>()
            + size_of::<[Value<'_>; 3]>()
            + size_of::<ApprovedCatalogRow>()
            + size_of::<Result<HostCatalogSelection, ConfigurationError>>();
        memory.reserve(size_of::<Self>() + workspace)?;
        let parsed = Document::parse(bytes, &mut memory);
        let document = memory.input(parsed)?;
        let root = document.root();
        memory.input(root.fields(&[
            "approved",
            "bindings_file",
            "catalog",
            "catalog_file",
            "input_store",
            "profile",
            "schema",
            "target",
            "version",
        ]))?;
        if word(root, "schema")? != "rava.host-selection" || number(field(root, "version")?)? != 1 {
            return Err(LoadError::Invalid(
                "unsupported host selection schema or version",
            ));
        }
        let catalog = digest(field(root, "catalog")?, &mut memory)?;
        let catalog_file = path(field(root, "catalog_file")?, &mut memory)?;
        let bindings_file = path(field(root, "bindings_file")?, &mut memory)?;
        let input_store = path(field(root, "input_store")?, &mut memory)?;
        let target = target(field(root, "target")?, &mut memory)?;
        let profile = profile(field(root, "profile")?)?;
        let rows = field(root, "approved")?;
        check_limit("host-approved rows", 4, rows.count())?;
        let mut approved = memory.vector(rows.count())?;
        for row in rows.array().map_err(invalid)? {
            row.fields(&["profile", "qualification", "target"])
                .map_err(invalid)?;
            approved.push(ApprovedCatalogRow {
                target: self::target(field(row, "target")?, &mut memory)?,
                profile: self::profile(field(row, "profile")?)?,
                qualification: digest(field(row, "qualification")?, &mut memory)?,
            });
        }
        if !approved
            .iter()
            .any(|row| row.target == target && row.profile == profile)
        {
            return Err(LoadError::Invalid(
                "the selected target and profile need explicit host approval",
            ));
        }
        let approval = HostCatalogSelection::new(catalog, approved, MAX_CATALOG_BYTES)?;
        let temporary = document.charge() + workspace + size_of::<Vec<ApprovedCatalogRow>>();
        drop(document);
        memory.used = memory
            .used
            .checked_sub(temporary)
            .expect("retained host selection");
        Ok(Self {
            approval,
            catalog_file,
            bindings_file,
            input_store,
            target,
            profile,
            metadata_bytes: memory.used,
            peak_metadata_bytes: memory.peak,
        })
    }

    /// Pin and read the explicitly selected file through ordinary no-follow components.
    pub fn load(path: &Path, remaining: usize) -> Result<Self, LoadError> {
        let mut ledger = Ledger {
            used: size_of::<Ledger>() + size_of::<SourceDirectory>(),
            maximum: remaining.min(MAX_CONFIGURATION_BYTES),
            resource: "host selection input bytes",
        };
        ledger.reserve(0)?;
        let root = SourceDirectory::open(Path::new("/")).map_err(io_error)?;
        let bytes = read(&root, path, None, MAX_BYTES, &mut ledger)?;
        let mut selection = Self::read(&bytes, ledger.remaining())?;
        selection.peak_metadata_bytes += ledger.used;
        Ok(selection)
    }

    pub fn approval(&self) -> &HostCatalogSelection {
        &self.approval
    }
    pub fn catalog_file(&self) -> &PathBuf {
        &self.catalog_file
    }
    pub fn bindings_file(&self) -> &Path {
        &self.bindings_file
    }
    pub fn input_store(&self) -> &Path {
        &self.input_store
    }
    pub fn target(&self) -> &str {
        &self.target
    }
    pub fn profile(&self) -> BuildProfile {
        self.profile
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }

    /// Read location records without opening runtime, compiler or SDK artifacts.
    pub fn load_bindings(&self, remaining: usize) -> Result<LocalBindings, LoadError> {
        let mut ledger = Ledger {
            used: size_of::<Ledger>() + size_of::<SourceDirectory>(),
            maximum: remaining.min(MAX_CONFIGURATION_BYTES),
            resource: "host local binding input bytes",
        };
        ledger.reserve(0)?;
        let root = SourceDirectory::open(Path::new("/")).map_err(io_error)?;
        let bytes = read(
            &root,
            &self.bindings_file,
            None,
            MAX_CATALOG_BYTES,
            &mut ledger,
        )?;
        LocalBindings::read(&bytes, self.approval.catalog_digest(), ledger.remaining())
    }
}

struct Memory {
    used: usize,
    peak: usize,
    maximum: usize,
}
impl Memory {
    fn reserve(&mut self, bytes: usize) -> Result<(), LoadError> {
        let total = self.used.saturating_add(bytes);
        self.peak = self.peak.max(total);
        check_limit("host selection metadata bytes", self.maximum, total)?;
        self.used = total;
        Ok(())
    }
    fn input<T>(&self, value: Result<T, InputError>) -> Result<T, LoadError> {
        value.map_err(|error| {
            if self.peak > self.maximum {
                limit("host selection metadata bytes", self.maximum, self.peak)
            } else {
                invalid(error)
            }
        })
    }
    fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, LoadError> {
        let result = self.document_vector(count);
        self.input(result)
    }
    fn text(&mut self, value: Value<'_>) -> Result<String, LoadError> {
        let result = value.text(self);
        self.input(result)
    }
}
impl DocumentBudget for Memory {
    fn reserve_document(&mut self, bytes: usize) -> Result<(), InputError> {
        self.reserve(bytes)
            .map_err(|_| InputError("host selection metadata exceeds its allowance"))
    }
}
fn invalid(error: InputError) -> LoadError {
    LoadError::Invalid(error.0)
}
fn field<'a>(value: Value<'a>, name: &str) -> Result<Value<'a>, LoadError> {
    value.field(name).map_err(invalid)
}
fn word<'a>(value: Value<'a>, name: &str) -> Result<&'a str, LoadError> {
    field(value, name)?.ascii().map_err(invalid)
}
fn number(value: Value<'_>) -> Result<u64, LoadError> {
    value.number().map_err(invalid)
}
fn digest(value: Value<'_>, memory: &mut Memory) -> Result<Digest, LoadError> {
    let raw = value.ascii().map_err(invalid)?;
    if !rava_source::identity::valid_digest(raw) {
        return Err(LoadError::Invalid(
            "host selection identities require lowercase SHA-256",
        ));
    }
    Digest::try_from(memory.text(value)?).map_err(invalid)
}
fn target(value: Value<'_>, memory: &mut Memory) -> Result<String, LoadError> {
    if !matches!(
        value.ascii().map_err(invalid)?,
        "aarch64-apple-darwin" | "aarch64-unknown-linux-gnu"
    ) {
        return Err(LoadError::Invalid("unsupported selected host target"));
    }
    memory.text(value)
}
fn profile(value: Value<'_>) -> Result<BuildProfile, LoadError> {
    match value.ascii().map_err(invalid)? {
        "development" => Ok(BuildProfile::Development),
        "release" => Ok(BuildProfile::Release),
        _ => Err(LoadError::Invalid("unsupported selected host profile")),
    }
}
fn path(value: Value<'_>, memory: &mut Memory) -> Result<PathBuf, LoadError> {
    check_limit(
        "host selection path bytes",
        MAX_PATH,
        value.text_len().map_err(invalid)?,
    )?;
    let text = memory.text(value)?;
    if text.contains('\\') {
        return Err(LoadError::Invalid(
            "host selection paths need ordinary components",
        ));
    }
    relative(Path::new(&text))?;
    let capacity = text.capacity();
    let path = PathBuf::from(text);
    memory.reserve(path.capacity().saturating_sub(capacity))?;
    Ok(path)
}

#[cfg(test)]
mod tests;
