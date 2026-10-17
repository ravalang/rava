//! Content preimages bind canonical instances to their complete source inventory.
use super::{
    CheckedInstanceGraph, Digest, InputError, Instance, ModuleId, ModuleOwner,
    document::{Document, Value},
    encoding,
    graph::{Budget, MAX_METADATA_BYTES, MAX_MODULES, domain, module_order, require},
};
use std::mem::size_of;

mod complete;
pub use complete::{CheckedContentSelection, CompleteContentGraph, ContentSourceRow};

#[derive(Debug)]
pub enum InstanceContent {
    Local {
        instance: Digest,
        canonical_content: Vec<u8>,
    },
    Published {
        instance: Digest,
        canonical_payload_index: Vec<u8>,
        canonical_manifest: Vec<u8>,
    },
}
impl InstanceContent {
    pub fn instance(&self) -> &Digest {
        match self {
            Self::Local { instance, .. } | Self::Published { instance, .. } => instance,
        }
    }
    fn heap_bytes(&self) -> usize {
        self.instance().storage_bytes().saturating_add(match self {
            Self::Local {
                canonical_content, ..
            } => canonical_content.capacity(),
            Self::Published {
                canonical_payload_index,
                canonical_manifest,
                ..
            } => canonical_payload_index
                .capacity()
                .saturating_add(canonical_manifest.capacity()),
        })
    }
}
#[derive(Debug)]
pub struct ContentModule {
    module: ModuleId,
    path: String,
    length: u64,
    digest: Digest,
}
impl ContentModule {
    pub fn module(&self) -> &ModuleId {
        &self.module
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn length(&self) -> u64 {
        self.length
    }
    pub fn digest(&self) -> &Digest {
        &self.digest
    }
}
#[derive(Debug)]
pub struct CheckedContentGraph {
    contents: Vec<InstanceContent>,
    modules: Vec<ContentModule>,
    metadata_bytes: usize,
}
impl CheckedContentGraph {
    pub fn admit(
        graph: &CheckedInstanceGraph,
        contents: Vec<InstanceContent>,
    ) -> Result<Self, InputError> {
        Self::admit_with_metadata_limit(graph, contents, MAX_METADATA_BYTES)
    }
    /// `maximum` includes the supplied graph and this admission's live storage.
    pub fn admit_with_metadata_limit(
        graph: &CheckedInstanceGraph,
        contents: Vec<InstanceContent>,
        maximum: usize,
    ) -> Result<Self, InputError> {
        require(
            contents.len() == graph.instances().len(),
            "each instance needs exactly one content preimage",
        )?;
        let retained = contents.iter().fold(
            size_of::<Self>().saturating_add(
                contents
                    .capacity()
                    .saturating_mul(size_of::<InstanceContent>()),
            ),
            |bytes, content| bytes.saturating_add(content.heap_bytes()),
        );
        let mut budget =
            Budget::with_limit(graph.metadata_bytes().saturating_add(retained), maximum)?;
        let mut modules = budget.vector::<ContentModule>(graph.modules().len())?;
        let mut total_source_bytes = 0u64;
        let mut standard = budget.vector::<String>(64)?;
        let standard_vector_charge = super::graph::vector_bytes::<String>(64);
        for ((expected, instance), content) in graph.instances().iter().zip(&contents) {
            require(
                expected == content.instance(),
                "content preimages must match sorted instance order",
            )?;
            match (instance, content) {
                (
                    Instance::Local {
                        local_content_digest,
                        ..
                    },
                    InstanceContent::Local {
                        canonical_content, ..
                    },
                ) => {
                    require(
                        encoding::hexadecimal(canonical_content).as_slice()
                            == local_content_digest.as_str().as_bytes(),
                        "local content differs from its instance digest",
                    )?;
                    let document = Document::parse(canonical_content, &mut budget)?;
                    read_local(
                        LocalAdmission {
                            graph,
                            owner: expected,
                            instance,
                        },
                        document.root(),
                        &mut modules,
                        &mut total_source_bytes,
                        &mut standard,
                        &mut budget,
                    )?;
                    let charge = document.charge();
                    drop(document);
                    budget.release(charge);
                }
                (Instance::Published { .. }, InstanceContent::Published { .. }) => {
                    return Err(InputError(
                        "published content admission requires its authenticated payload provider",
                    ));
                }
                _ => return Err(InputError("instance and content preimage kinds differ")),
            }
        }
        require(
            standard.is_empty() != graph.semantic_context().standard_bundle_digest.is_some(),
            "Standard context must match the complete manifest union",
        )?;
        modules.sort_unstable_by(|left, right| module_order(&left.module, &right.module));
        require(
            modules.len() == graph.modules().len()
                && modules
                    .iter()
                    .zip(graph.modules())
                    .all(|(actual, expected)| actual.module == *expected),
            "content module inventory differs from the admitted graph",
        )?;
        let standard_charge =
            standard_vector_charge + standard.iter().map(String::capacity).sum::<usize>();
        drop(standard);
        budget.release(standard_charge);
        // The retained Self already contains this Vec header.
        budget.release(size_of::<Vec<ContentModule>>());
        Ok(Self {
            contents,
            modules,
            metadata_bytes: budget.used() - graph.metadata_bytes(),
        })
    }
    pub fn module(&self, module: &ModuleId) -> Option<&ContentModule> {
        self.modules
            .binary_search_by(|value| module_order(&value.module, module))
            .ok()
            .map(|index| &self.modules[index])
    }
    pub fn modules(&self) -> &[ContentModule] {
        &self.modules
    }
    pub fn contents(&self) -> &[InstanceContent] {
        &self.contents
    }
    pub fn into_contents(self) -> Vec<InstanceContent> {
        self.contents
    }
    /// Retained logical bytes, excluding the separately retained instance graph.
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
}

struct File<'a> {
    path: String,
    length: u64,
    digest: &'a str,
}
fn relative_path(value: &str) -> bool {
    !value.is_empty()
        && !value.contains(['\\', '\0'])
        && value
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".."))
}
/// Design 61's `[native]` table in a normalized local manifest: null, or sorted
/// unique contained declaration and input paths, every declaration an input,
/// at most 256 declarations and 4,096 inputs. Returns the input paths.
pub(super) fn native_inputs(
    value: Value<'_>,
    budget: &mut Budget,
) -> Result<Vec<String>, InputError> {
    if value.null() {
        return Ok(Vec::new());
    }
    value.fields(&["declarations", "inputs"])?;
    let mut read = |name: &str, maximum: usize| -> Result<Vec<String>, InputError> {
        let entries = value.field(name)?;
        require(
            entries.count() <= maximum,
            "native table exceeds its path bound",
        )?;
        let mut paths = budget.vector::<String>(entries.count())?;
        for entry in entries.array()? {
            let path = entry.text(budget)?;
            require(
                relative_path(&path)
                    && path.len() <= 4096
                    && paths
                        .last()
                        .is_none_or(|previous: &String| previous < &path),
                "native paths must be sorted, unique and contained",
            )?;
            paths.push(path);
        }
        Ok(paths)
    };
    let declarations = read("declarations", 256)?;
    let inputs = read("inputs", 4096)?;
    require(
        !declarations.is_empty()
            && declarations
                .iter()
                .all(|path| inputs.binary_search(path).is_ok()),
        "every native declaration is also a native input",
    )?;
    Ok(inputs)
}
struct LocalAdmission<'a> {
    graph: &'a CheckedInstanceGraph,
    owner: &'a Digest,
    instance: &'a Instance,
}
fn read_local(
    admission: LocalAdmission<'_>,
    root: Value<'_>,
    modules: &mut Vec<ContentModule>,
    total_source_bytes: &mut u64,
    standard_union: &mut Vec<String>,
    budget: &mut Budget,
) -> Result<(), InputError> {
    let LocalAdmission {
        graph,
        owner,
        instance,
    } = admission;
    let manifest = read_manifest(
        &LocalAdmission {
            graph,
            owner,
            instance,
        },
        root,
        standard_union,
        budget,
        false,
    )?;
    let value = root.field("value")?;
    let declarations = manifest.field("modules")?;
    require(
        declarations.count()
            <= graph
                .modules()
                .len()
                .min(MAX_MODULES)
                .saturating_sub(modules.len()),
        "content exceeds 256 modules",
    )?;
    let native = native_inputs(manifest.field("native")?, budget)?;
    let temporary_start = budget.used();
    let files_value = value.field("files")?;
    require(
        files_value.count() == declarations.count() + native.len(),
        "local files must exactly cover declared modules and native inputs",
    )?;
    let mut files = budget.vector::<File<'_>>(files_value.count())?;
    let mut previous_path = String::new();
    let mut native_seen = 0usize;
    for file in files_value.array()? {
        file.fields(&["digest", "length", "path"])?;
        let path = file.field("path")?.text(budget)?;
        let length = file.field("length")?.number()?;
        let digest = file.field("digest")?.ascii()?;
        require(
            relative_path(&path) && crate::identity::valid_digest(digest),
            "invalid local source path or digest",
        )?;
        require(
            previous_path.is_empty() || previous_path < path,
            "local file paths must be unique and sorted",
        )?;
        previous_path.clone_from(&path);
        if native.binary_search(&path).is_ok() {
            native_seen += 1;
            continue;
        }
        require(
            files
                .iter()
                .all(|previous| !previous.path.eq_ignore_ascii_case(&path)),
            "local file paths must be unique and sorted without case collisions",
        )?;
        *total_source_bytes = total_source_bytes
            .checked_add(length)
            .filter(|bytes| *bytes <= 16 * 1024 * 1024)
            .ok_or(InputError("content source inventory exceeds 16 MiB"))?;
        files.push(File {
            path,
            length,
            digest,
        });
    }
    require(
        native_seen == native.len(),
        "every native input needs one content file",
    )?;
    drop(native);
    // Track temporary paths separately while new retained module records coexist.
    let file_charge = budget.used() - temporary_start;
    let module_start = modules.len();
    let mut previous_domain = "";
    for declaration in declarations.array()? {
        declaration.fields(&["domain", "path"])?;
        let name = declaration.field("domain")?.ascii()?;
        require(
            domain(name) && name > previous_domain,
            "local modules must be sorted unique domains",
        )?;
        previous_domain = name;
        let path = declaration.field("path")?.text(budget)?;
        let file = files
            .binary_search_by(|file| file.path.cmp(&path))
            .ok()
            .map(|index| &files[index])
            .ok_or(InputError("mapped module has no content file"))?;
        require(
            modules[module_start..]
                .iter()
                .all(|module| module.path != path),
            "two domains map the same content file",
        )?;
        let owner = Digest::try_from(budget.text(owner.as_str())?)?;
        let name = budget.text(name)?;
        let digest = Digest::try_from(budget.text(file.digest)?)?;
        modules.push(ContentModule {
            module: ModuleId {
                owner: ModuleOwner::Local { instance: owner },
                domain: name,
            },
            path,
            length: file.length,
            digest,
        });
    }
    let package = manifest.field("package")?;
    if package.null() {
        require(owner == graph.root(), "a dependency needs package metadata")?;
    } else {
        package.fields(&["exports", "name", "version"])?;
        require(
            super::records::package_name(package.field("name")?.ascii()?),
            "invalid local package name",
        )?;
        super::Version::validate(package.field("version")?.ascii()?)?;
        let mut previous = "";
        for export in package.field("exports")?.array()? {
            let export = export.ascii()?;
            require(
                export > previous
                    && modules[module_start..]
                        .iter()
                        .any(|module| module.module.domain == export),
                "package exports must name sorted unique mapped domains",
            )?;
            previous = export;
        }
    }
    drop(files);
    budget.release(file_charge);
    Ok(())
}

fn read_manifest<'a>(
    admission: &LocalAdmission<'_>,
    root: Value<'a>,
    standard_union: &mut Vec<String>,
    budget: &mut Budget,
    complete: bool,
) -> Result<Value<'a>, InputError> {
    let LocalAdmission {
        graph, instance, ..
    } = admission;
    root.fields(&["schema", "value", "version"])?;
    require(
        root.field("schema")?.ascii()? == "rava.local-content"
            && root.field("version")?.number()? == 1,
        "unsupported local content envelope",
    )?;
    let value = root.field("value")?;
    value.fields(&["files", "manifest"])?;
    let manifest = value.field("manifest")?;
    require(
        manifest.encoded_len() <= super::MAX_MANIFEST_BYTES,
        "canonical local manifest exceeds 256 KiB",
    )?;
    manifest.fields(&[
        "build",
        "dependencies",
        "modules",
        "native",
        "package",
        "project",
        "standard",
    ])?;
    require(
        complete || manifest.field("build")?.null(),
        "local content requires the admitted build provider",
    )?;
    native_inputs(manifest.field("native")?, budget)?;
    let project = manifest.field("project")?;
    project.fields(&["language", "markdown", "unicode"])?;
    // The language versions `rava_core::LanguageProfile::from_language`
    // admits: 0.0.1, its earlier spelling 0.1, 0.0.2 and 0.0.3.
    require(
        ["0.0.1", "0.1", "0.0.2", "0.0.3"].contains(&project.field("language")?.ascii()?)
            && project.field("markdown")?.ascii()? == "commonmark-0.31.2-safe"
            && project.field("unicode")?.ascii()? == "16.0.0",
        "local manifest profile differs from the supported profiles",
    )?;
    let dependencies = manifest.field("dependencies")?;
    require(
        dependencies.count() == instance.dependencies().len(),
        "content dependency bindings differ from instance",
    )?;
    for (actual, expected) in dependencies.array()?.zip(instance.dependencies()) {
        actual.fields(&["alias", "instance", "kind"])?;
        require(
            actual.field("alias")?.ascii()? == expected.alias.as_str()
                && actual.field("instance")?.ascii()? == expected.instance.as_str()
                && actual.field("kind")?.ascii()? == "local",
            "local manifest dependency differs from instance binding",
        )?;
        require(
            matches!(
                graph.instance(expected.instance.as_str()),
                Some(Instance::Local { .. })
            ),
            "local content binds a nonlocal dependency",
        )?;
    }
    let standard = manifest.field("standard")?;
    require(
        standard.count() <= 64,
        "manifest exceeds 64 Standard modules",
    )?;
    let mut previous = "";
    for entry in standard.array()? {
        let name = entry.ascii()?;
        require(
            domain(name) && name.starts_with("Rava.") && name > previous,
            "Standard modules must be sorted unique Rava domains",
        )?;
        previous = name;
        if let Err(index) = standard_union.binary_search_by(|item| item.as_str().cmp(name)) {
            require(
                standard_union.len() < 64,
                "manifest union exceeds 64 Standard modules",
            )?;
            let name_copy = budget.text(name)?;
            if complete {
                budget.reserve(name_copy.capacity().saturating_sub(name.len()))?;
            }
            standard_union.insert(index, name_copy);
        }
    }
    Ok(manifest)
}
