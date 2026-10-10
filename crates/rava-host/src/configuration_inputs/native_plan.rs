//! Pure expansion of an admitted native profile into explicit host locations.
use super::{Ledger, LoadError, MAX_COMPONENTS, MAX_PATH, check_limit};
use rava_source::{
    configuration::{
        Argument, CheckedConfiguration, DriverStage, EnvironmentValue, MAX_CONFIGURATION_BYTES,
        MAX_OBJECTS, PathSlot, PrivateDirectory, ToolInvocation,
    },
    package_identity::Digest,
};
use std::{
    ffi::{OsStr, OsString},
    mem::size_of,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct NativeLocation {
    pub inventory: Digest,
    pub root: PathBuf,
}

/// Retains the supplied allocation capacities through binding admission.
#[derive(Debug)]
pub struct NativeLocations(Vec<NativeLocation>);
impl NativeLocations {
    pub fn from_rows(rows: Vec<NativeLocation>) -> Self {
        Self(rows)
    }
    pub fn rows(&self) -> &[NativeLocation] {
        &self.0
    }
    pub fn metadata_bytes(&self) -> usize {
        self.0.iter().fold(
            size_of::<Self>().saturating_add(
                self.0
                    .capacity()
                    .saturating_mul(size_of::<NativeLocation>()),
            ),
            |total, row| {
                total
                    .saturating_add(row.inventory.storage_bytes())
                    .saturating_add(row.root.capacity())
            },
        )
    }
}

#[derive(Debug)]
pub struct BoundCommand {
    executable: PathBuf,
    arguments: Vec<OsString>,
}
impl BoundCommand {
    pub fn executable(&self) -> &Path {
        &self.executable
    }
    pub fn arguments(&self) -> &[OsString] {
        &self.arguments
    }
}

#[derive(Debug)]
pub struct BoundDriverStage {
    stage: DriverStage,
    commands: Vec<BoundCommand>,
}
impl BoundDriverStage {
    pub fn stage(&self) -> DriverStage {
        self.stage
    }
    pub fn commands(&self) -> &[BoundCommand] {
        &self.commands
    }
}

#[derive(Debug)]
pub struct BoundEnvironment {
    name: OsString,
    value: OsString,
}
impl BoundEnvironment {
    pub fn name(&self) -> &OsStr {
        &self.name
    }
    pub fn value(&self) -> &OsStr {
        &self.value
    }
}

#[derive(Debug)]
struct Paths {
    source: PathBuf,
    object: PathBuf,
    runtime: PathBuf,
    output: PathBuf,
    home: PathBuf,
    temporary: PathBuf,
    tools: PathBuf,
}
impl Paths {
    fn slot(&self, slot: PathSlot) -> &Path {
        match slot {
            PathSlot::Source => &self.source,
            PathSlot::Object => &self.object,
            PathSlot::Runtime => &self.runtime,
            PathSlot::Output => &self.output,
        }
    }
    fn private(&self, directory: PrivateDirectory) -> &Path {
        match directory {
            PrivateDirectory::Home => &self.home,
            PrivateDirectory::Temporary => &self.temporary,
            PrivateDirectory::Tools => &self.tools,
        }
    }
}

/// A bound plan still needs physical input verification before execution.
#[derive(Debug)]
pub struct BoundNativePlan<'a> {
    configuration: &'a CheckedConfiguration,
    locations: &'a NativeLocations,
    stage: &'a PathBuf,
    /// A composed runtime archive linked in place of the catalog runtime
    /// (Design 111); the caller verifies its bytes around the link.
    runtime_override: Option<&'a Path>,
    paths: Paths,
    compile: BoundCommand,
    link: BoundCommand,
    expanded: Vec<BoundDriverStage>,
    environment: Vec<BoundEnvironment>,
    metadata_bytes: usize,
}
impl<'a> BoundNativePlan<'a> {
    pub fn bind(
        configuration: &'a CheckedConfiguration,
        locations: &'a NativeLocations,
        stage: &'a PathBuf,
        remaining_metadata: usize,
    ) -> Result<Self, LoadError> {
        Self::bind_inner(
            configuration,
            locations,
            stage,
            remaining_metadata,
            false,
            None,
        )
    }
    /// Bind with a composed runtime archive in the runtime slot. The catalog
    /// runtime inventory is still observed; only the link input changes.
    pub fn bind_with_runtime(
        configuration: &'a CheckedConfiguration,
        locations: &'a NativeLocations,
        stage: &'a PathBuf,
        remaining_metadata: usize,
        runtime: Option<&'a Path>,
    ) -> Result<Self, LoadError> {
        Self::bind_inner(
            configuration,
            locations,
            stage,
            remaining_metadata,
            false,
            runtime,
        )
    }
    pub fn bind_canonical(
        observations: &super::native_files::ObservedNativeNamespaces<'a>,
        locations: &'a NativeLocations,
        remaining_metadata: usize,
    ) -> Result<Self, LoadError> {
        observations.check_canonical_locations(locations)?;
        let original = observations.plan();
        Self::bind_inner(
            original.configuration,
            locations,
            original.stage,
            remaining_metadata,
            true,
            original.runtime_override,
        )
    }
    fn bind_inner(
        configuration: &'a CheckedConfiguration,
        locations: &'a NativeLocations,
        stage: &'a PathBuf,
        remaining_metadata: usize,
        shared_stage: bool,
        runtime_override: Option<&'a Path>,
    ) -> Result<Self, LoadError> {
        let mut ledger = Ledger {
            used: 0,
            maximum: remaining_metadata.min(MAX_CONFIGURATION_BYTES),
            resource: "native invocation metadata bytes",
        };
        ledger.reserve(size_of::<Self>() + size_of::<NativeLocations>())?;
        check_limit("native inventory bindings", MAX_OBJECTS, locations.0.len())?;
        ledger.reserve(
            locations
                .0
                .capacity()
                .saturating_mul(size_of::<NativeLocation>()),
        )?;
        absolute(stage, false)?;
        if !shared_stage {
            ledger.reserve(size_of::<PathBuf>() + stage.capacity())?;
        }
        let catalog = configuration.catalog();
        if !locations
            .0
            .windows(2)
            .all(|rows| rows[0].inventory < rows[1].inventory)
        {
            return Err(LoadError::Invalid(
                "native bindings require distinct sorted inventory identities",
            ));
        }
        for row in &locations.0 {
            absolute(&row.root, true)?;
            ledger.reserve(
                row.inventory
                    .storage_bytes()
                    .saturating_add(row.root.capacity()),
            )?;
            if catalog.artifact(&row.inventory).is_none()
                && catalog.native_tool(&row.inventory).is_none()
                && catalog.tool_data(&row.inventory).is_none()
            {
                return Err(LoadError::Invalid(
                    "native binding must name a physical inventory in the selected catalog",
                ));
            }
        }
        let settings = catalog
            .profile_settings(&configuration.record().toolchain.profile_settings)
            .expect("checked Configuration profile settings");
        let runtime_id = &configuration.record().toolchain.runtime;
        let runtime = catalog
            .artifact(runtime_id)
            .expect("checked runtime inventory");
        let paths = Paths {
            source: child(stage, "module.ll", &mut ledger)?,
            object: child(stage, "module.o", &mut ledger)?,
            runtime: match runtime_override {
                Some(path) => {
                    absolute(path, false)?;
                    let copied = copy(path.as_os_str(), &mut ledger)?;
                    PathBuf::from(copied)
                }
                None => inventory_path(locations, runtime_id, &runtime.files[0].path, &mut ledger)?,
            },
            output: child(stage, "application", &mut ledger)?,
            home: child(stage, "home", &mut ledger)?,
            temporary: child(stage, "temporary", &mut ledger)?,
            tools: child(stage, "tools", &mut ledger)?,
        };
        let context = Expansion {
            configuration,
            locations,
            paths: &paths,
        };
        let compile = context.invocation(&settings.compile, &mut ledger)?;
        let link = context.invocation(&settings.link, &mut ledger)?;
        let mut expanded = vector(settings.driver_commands.len(), &mut ledger)?;
        for stage in &settings.driver_commands {
            let mut commands = vector(stage.commands.len(), &mut ledger)?;
            for command in &stage.commands {
                commands.push(BoundCommand {
                    executable: inventory_path(
                        locations,
                        &command.executable.inventory,
                        &command.executable.path,
                        &mut ledger,
                    )?,
                    arguments: context.arguments(&command.arguments, &mut ledger)?,
                });
            }
            expanded.push(BoundDriverStage {
                stage: stage.stage,
                commands,
            });
        }
        let mut environment = vector(settings.environment.len(), &mut ledger)?;
        for entry in &settings.environment {
            let name = copy(OsStr::new(&entry.name), &mut ledger)?;
            let value = match &entry.value {
                EnvironmentValue::Literal(value) => copy(OsStr::new(value), &mut ledger)?,
                EnvironmentValue::PrivateDirectory(directory) => {
                    copy(paths.private(*directory).as_os_str(), &mut ledger)?
                }
                EnvironmentValue::InventoryPath(path) => {
                    inventory_path(locations, &path.inventory, &path.path, &mut ledger)?
                        .into_os_string()
                }
            };
            environment.push(BoundEnvironment { name, value });
        }
        Ok(Self {
            configuration,
            locations,
            stage,
            runtime_override,
            paths,
            compile,
            link,
            expanded,
            environment,
            metadata_bytes: ledger.used,
        })
    }
    pub fn configuration(&self) -> &CheckedConfiguration {
        self.configuration
    }
    pub fn locations(&self) -> &NativeLocations {
        self.locations
    }
    pub fn stage_directory(&self) -> &Path {
        self.stage
    }
    pub fn slot(&self, slot: PathSlot) -> &Path {
        self.paths.slot(slot)
    }
    pub fn private_directory(&self, directory: PrivateDirectory) -> &Path {
        self.paths.private(directory)
    }
    pub fn compile(&self) -> &BoundCommand {
        &self.compile
    }
    pub fn link(&self) -> &BoundCommand {
        &self.link
    }
    pub fn expanded(&self) -> &[BoundDriverStage] {
        &self.expanded
    }
    pub fn environment(&self) -> &[BoundEnvironment] {
        &self.environment
    }
    pub fn working_directory(&self) -> &Path {
        Path::new("/")
    }
    pub fn clears_environment(&self) -> bool {
        true
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
}

struct Expansion<'a> {
    configuration: &'a CheckedConfiguration,
    locations: &'a NativeLocations,
    paths: &'a Paths,
}
impl Expansion<'_> {
    fn invocation(
        &self,
        invocation: &ToolInvocation,
        ledger: &mut Ledger,
    ) -> Result<BoundCommand, LoadError> {
        let selected = self
            .configuration
            .record()
            .toolchain
            .native_tools
            .iter()
            .find(|tool| tool.key == invocation.tool)
            .expect("admitted selected tool key");
        let tool = self
            .configuration
            .catalog()
            .native_tool(&selected.digest)
            .expect("admitted native tool");
        Ok(BoundCommand {
            executable: inventory_path(self.locations, &selected.digest, &tool.entry, ledger)?,
            arguments: self.arguments(&invocation.arguments, ledger)?,
        })
    }
    fn arguments(
        &self,
        arguments: &[Argument],
        ledger: &mut Ledger,
    ) -> Result<Vec<OsString>, LoadError> {
        let mut result = vector(arguments.len(), ledger)?;
        for argument in arguments {
            let value = match argument {
                Argument::Literal(value) => copy(OsStr::new(value), ledger)?,
                Argument::Slot(slot) => copy(self.paths.slot(*slot).as_os_str(), ledger)?,
                Argument::InventoryPath(path) => {
                    inventory_path(self.locations, &path.inventory, &path.path, ledger)?
                        .into_os_string()
                }
                Argument::InventoryDirectory(directory) => inventory_path(
                    self.locations,
                    &directory.inventory,
                    &directory.path,
                    ledger,
                )?
                .into_os_string(),
                Argument::PrefixedDirectory { prefix, directory } => prefixed(
                    self.locations,
                    &directory.inventory,
                    &directory.path,
                    prefix,
                    ledger,
                )?,
                Argument::PrefixedPath {
                    prefix,
                    inventory,
                    path,
                } => prefixed(self.locations, inventory, path, prefix, ledger)?,
            };
            result.push(value);
        }
        Ok(result)
    }
}

pub(super) fn absolute(path: &Path, root_allowed: bool) -> Result<(), LoadError> {
    let bytes = path.as_os_str().as_bytes();
    check_limit("native binding path bytes", MAX_PATH, bytes.len())?;
    if bytes == b"/" && root_allowed {
        return Ok(());
    }
    if !path.is_absolute()
        || bytes.contains(&0)
        || bytes[1..]
            .split(|byte| *byte == b'/')
            .any(|component| component.is_empty() || component == b"." || component == b"..")
    {
        return Err(LoadError::Invalid(
            "native binding paths require absolute ordinary components",
        ));
    }
    check_limit(
        "native binding path components",
        MAX_COMPONENTS,
        path.components().count(),
    )
}
fn vector<T>(length: usize, ledger: &mut Ledger) -> Result<Vec<T>, LoadError> {
    ledger.reserve(length.saturating_mul(size_of::<T>()))?;
    let mut result = Vec::new();
    result
        .try_reserve_exact(length)
        .map_err(|_| ledger.allocation())?;
    ledger.reserve((result.capacity() - length).saturating_mul(size_of::<T>()))?;
    Ok(result)
}
fn concatenate(parts: &[&OsStr], ledger: &mut Ledger) -> Result<OsString, LoadError> {
    let length = parts.iter().fold(0usize, |size, part| {
        size.saturating_add(part.as_bytes().len())
    });
    ledger.reserve(length)?;
    let mut result = OsString::new();
    result
        .try_reserve_exact(length)
        .map_err(|_| ledger.allocation())?;
    ledger.reserve(result.capacity() - length)?;
    for part in parts {
        result.push(part);
    }
    Ok(result)
}
fn copy(text: &OsStr, ledger: &mut Ledger) -> Result<OsString, LoadError> {
    concatenate(&[text], ledger)
}
fn root<'a>(locations: &'a NativeLocations, digest: &Digest) -> Result<&'a Path, LoadError> {
    locations
        .0
        .binary_search_by(|row| row.inventory.cmp(digest))
        .map(|index| locations.0[index].root.as_path())
        .map_err(|_| LoadError::InputsMissing)
}
fn path_parts<'a>(root: &'a Path, relative: &'a str) -> Result<[&'a OsStr; 3], LoadError> {
    let suffix = relative;
    let separator = if suffix.is_empty() || root == Path::new("/") {
        ""
    } else {
        "/"
    };
    let length = root
        .as_os_str()
        .as_bytes()
        .len()
        .saturating_add(separator.len())
        .saturating_add(suffix.len());
    check_limit("native binding path bytes", MAX_PATH, length)?;
    let components = root
        .components()
        .count()
        .saturating_add(if suffix.is_empty() {
            0
        } else {
            suffix.split('/').count()
        });
    check_limit("native binding path components", MAX_COMPONENTS, components)?;
    Ok([root.as_os_str(), OsStr::new(separator), OsStr::new(suffix)])
}
fn child(root: &Path, relative: &str, ledger: &mut Ledger) -> Result<PathBuf, LoadError> {
    Ok(PathBuf::from(concatenate(
        &path_parts(root, relative)?,
        ledger,
    )?))
}
fn inventory_path(
    locations: &NativeLocations,
    digest: &Digest,
    path: &str,
    ledger: &mut Ledger,
) -> Result<PathBuf, LoadError> {
    child(root(locations, digest)?, path, ledger)
}
fn prefixed(
    locations: &NativeLocations,
    digest: &Digest,
    path: &str,
    prefix: &str,
    ledger: &mut Ledger,
) -> Result<OsString, LoadError> {
    let parts = path_parts(root(locations, digest)?, path)?;
    concatenate(&[OsStr::new(prefix), parts[0], parts[1], parts[2]], ledger)
}
