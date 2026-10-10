//! Native declarations in a resolved package graph (Designs 61, 65 and 110).
//!
//! After graph resolution each package's `[native]` declarations and recipes
//! are read from its captured native inputs, checked, and expanded into exact
//! execution plans. Nothing here runs a native tool. A configuration that
//! composes native code requires a graph with native declarations, and a pure
//! configuration refuses one.
use super::{Package, local::CapturedLocalNode};
use rava_source::{
    Diagnostic,
    diagnostic::{Explanation, FactValue, Reason},
    native::*,
    package_identity::{Digest, ModuleId, ModuleOwner},
};
use std::{collections::BTreeMap, path::PathBuf};

/// One declaration with its recipes, ready for planning and building.
#[derive(Debug)]
pub struct NativeDeclaration {
    /// The package root holding the declaration's own native inputs.
    pub root: PathBuf,
    pub owner: ModuleId,
    pub path: String,
    pub declaration: Declaration,
    /// The declaration's original canonical JSON bytes.
    pub bytes: Vec<u8>,
    pub digest: Digest,
    pub recipes: Vec<NativeRecipe>,
    /// The package's declared native inputs, by path.
    pub own: BTreeMap<String, FileIdentity>,
    /// Each direct dependency's files (modules and native inputs), by alias and path.
    pub dependencies: BTreeMap<(String, String), FileIdentity>,
    /// Each direct dependency's root, by alias.
    pub dependency_roots: BTreeMap<String, PathBuf>,
    /// SHA-256 of the declaration's native input closure.
    pub closure: Digest,
    /// SHA-256 of the declaration's prerequisites.
    pub prerequisites: Digest,
}

#[derive(Debug)]
pub struct NativeRecipe {
    pub path: String,
    pub recipe: Recipe,
    pub digest: Digest,
}

pub fn native_error(detail: impl Into<String>, reason: NativeReason) -> Diagnostic {
    native_failure(detail.into(), reason, None)
}

/// A native failure located in a native input, such as a declaration string.
pub fn native_error_at(
    detail: impl Into<String>,
    reason: NativeReason,
    path: &str,
    span: rava_source::Span,
) -> Diagnostic {
    native_failure(detail.into(), reason, Some((path, span)))
}

fn native_failure(
    detail: String,
    reason: NativeReason,
    at: Option<(&str, rava_source::Span)>,
) -> Diagnostic {
    let mut explanation = Explanation::new(Reason::PackageInput);
    let span = at.map(|(_, span)| span);
    super::diagnostics::source(
        &mut explanation,
        std::path::Path::new(at.map_or("rava.toml [native]", |(path, _)| path)),
        span,
    );
    explanation.fact(FactValue::Operation("prepare native code".into()), None);
    super::diagnostics::requirement(
        &mut explanation,
        "R066",
        &format!("{}: {detail}", reason.as_str()),
        span,
    );
    super::diagnostics::finish("E_NATIVE", "R066", &detail, span, explanation, &detail)
}

fn from_native(error: NativeError) -> Diagnostic {
    native_error(error.detail, error.reason)
}

fn nodes(package: &Package) -> &[CapturedLocalNode] {
    package
        .resolved_sources()
        .map(|graph| graph.discovery().nodes())
        .unwrap_or(&[])
}

/// A pure configuration refuses native code; a native configuration requires it.
/// The digest of a declaration's sorted recipe digests: its
/// QualificationCampaign `build_plan` and its lock `recipe`.
pub fn build_plan_digest(declaration: &NativeDeclaration) -> Result<Digest, Diagnostic> {
    let mut recipes: Vec<&str> = declaration
        .recipes
        .iter()
        .map(|recipe| recipe.digest.as_str())
        .collect();
    recipes.sort_unstable();
    rava_source::native::encode_with_digest(
        &serde_json::json!({"schema": "rava.native.adapter-build-plans", "version": 1, "recipes": recipes}),
        1 << 20,
    )
    .map(|(_, digest)| digest)
    .map_err(|error| native_error(error.detail, error.reason))
}

/// Check a lock's native entries against what this package derives (Design
/// 111, implementation notes): one selection per declaration with its owner,
/// descriptor, closure, prerequisites and build plan, in order, and one
/// observation of each selected admission. Admissions and composition plans
/// are the host's to check against its current policy.
pub fn check_locked(
    package: &Package,
    native: &rava_source::native::LockedNative,
) -> Result<(), Diagnostic> {
    let declarations = declarations(package)?;
    if declarations.is_empty() {
        return if native.is_empty() {
            Ok(())
        } else {
            Err(native_error(
                "the lock names native selections, but no package in this graph declares native code",
                NativeReason::InvalidConfiguration,
            ))
        };
    }
    if native.selections.is_empty() {
        return Err(native_error(
            "an ordinary lock of native code needs admitted native records; run `rava lock --native-policy` with the host's policy",
            NativeReason::NotAuthorized,
        ));
    }
    let derivations = package.adapter_derivations().map_err(|mut diagnostics| {
        if diagnostics.is_empty() {
            native_error(
                "the native declarations do not derive",
                NativeReason::InvalidConfiguration,
            )
        } else {
            diagnostics.remove(0)
        }
    })?;
    let mut expected = Vec::with_capacity(declarations.len());
    for declaration in &declarations {
        let derived = derivations
            .iter()
            .find(|d| d.path == declaration.path && d.root == declaration.root)
            .ok_or_else(|| {
                native_error(
                    format!("declaration {} has no derived descriptor", declaration.path),
                    NativeReason::InvalidConfiguration,
                )
            })?;
        expected.push((
            rava_source::native::owner_key(&declaration.owner),
            declaration.owner.clone(),
            derived.digest.clone(),
            declaration.closure.clone(),
            declaration.prerequisites.clone(),
            build_plan_digest(declaration)?,
        ));
    }
    expected.sort_by(|a, b| (&a.0, a.2.as_str()).cmp(&(&b.0, b.2.as_str())));
    let stale = || {
        native_error(
            "the lock's native selections do not match the package's native declarations; refresh the lock",
            NativeReason::InvalidConfiguration,
        )
    };
    if expected.len() != native.selections.len() {
        return Err(stale());
    }
    for ((_, owner, descriptor, closure, prerequisites, recipe), selection) in
        expected.iter().zip(&native.selections)
    {
        if &selection.owner != owner
            || &selection.descriptor != descriptor
            || &selection.closure != closure
            || &selection.prerequisites != prerequisites
            || &selection.recipe != recipe
        {
            return Err(stale());
        }
    }
    let mut admissions: Vec<&Digest> = native.selections.iter().map(|s| &s.admission).collect();
    admissions.sort();
    admissions.dedup();
    let mut observed: Vec<&Digest> = native
        .observations
        .iter()
        .map(|o| &o.record_digest)
        .collect();
    observed.sort();
    if admissions != observed
        || native.observations.iter().any(|o| {
            !rava_source::native::record_key(&o.authority) || o.next_review <= o.observed_at
        })
    {
        return Err(native_error(
            "the lock needs one observation of each selected admission",
            NativeReason::InvalidConfiguration,
        ));
    }
    Ok(())
}

pub fn check_context(package: &Package) -> Result<(), Diagnostic> {
    let native_graph = nodes(package)
        .iter()
        .any(|node| node.manifest().native.is_some());
    let native_configuration = package.configuration().is_some_and(|c| c.is_native());
    match (native_graph, native_configuration) {
        (true, false) => Err(native_error(
            "this package graph declares native code; use `rava native` with --native-policy",
            NativeReason::UnsupportedContext,
        )),
        (false, true) => Err(native_error(
            "--native-policy selects native composition, but no package in this graph declares native code",
            NativeReason::UnsupportedContext,
        )),
        _ => Ok(()),
    }
}

/// The sorted path/length/digest identity of every file in a node.
fn identity_files(node: &CapturedLocalNode) -> BTreeMap<String, FileIdentity> {
    node.files()
        .iter()
        .map(|file| {
            (
                file.path().as_str().to_string(),
                FileIdentity {
                    length: file.length(),
                    digest: file.digest().clone(),
                },
            )
        })
        .chain(node.native().iter().map(|file| {
            (
                file.path().as_str().to_string(),
                FileIdentity {
                    length: file.length(),
                    digest: file.digest().clone(),
                },
            )
        }))
        .collect()
}

#[derive(Serialize)]
struct ClosureRow<'a> {
    key: &'a str,
    kind: NativeInputKind,
    digest: &'a Digest,
    dependency_keys: &'a [String],
    target: &'a Option<String>,
    license_record: &'a str,
}
use serde::Serialize;

/// One declaration as captured: its owner module, path, checked record and
/// original JSON snapshot.
pub(crate) struct DeclarationSource<'a> {
    pub owner: ModuleId,
    pub path: &'a str,
    pub declaration: Declaration,
    pub snapshot: &'a rava_source::SourceSnapshot,
}

/// Every declaration in a captured graph, read from the snapshots taken at
/// capture. `instance` gives each node's canonical instance digest.
pub(crate) fn declaration_sources<'a>(
    nodes: &'a [CapturedLocalNode],
    instance: impl Fn(&CapturedLocalNode) -> Option<Digest>,
) -> Result<Vec<DeclarationSource<'a>>, Diagnostic> {
    let mut result = Vec::new();
    for node in nodes {
        let Some(table) = &node.manifest().native else {
            continue;
        };
        for path in &table.declarations {
            let snapshot = node
                .native()
                .iter()
                .find(|file| file.path().as_str() == path)
                .and_then(|file| file.source())
                .ok_or_else(|| {
                    native_error(
                        format!("{path} is not a captured native declaration"),
                        NativeReason::InputsMissing,
                    )
                })?;
            let whole = snapshot
                .span(0..snapshot.text().len())
                .expect("whole declaration");
            let (declaration, _) = Declaration::read(snapshot.text().as_bytes())
                .map_err(|error| native_error_at(error.detail, error.reason, path, whole))?;
            let instance = instance(node).ok_or_else(|| {
                native_error(
                    "a native declaration's package has no canonical instance",
                    NativeReason::UnsupportedContext,
                )
            })?;
            result.push(DeclarationSource {
                owner: ModuleId {
                    owner: ModuleOwner::Local { instance },
                    domain: declaration.owner_module.clone(),
                },
                path,
                declaration,
                snapshot,
            });
        }
    }
    Ok(result)
}

/// Every declaration in the graph, with verified recipes and inputs.
pub fn declarations(package: &Package) -> Result<Vec<NativeDeclaration>, Diagnostic> {
    let graph = package.resolved_sources().ok_or_else(|| {
        native_error(
            "native planning needs a resolved package graph",
            NativeReason::UnsupportedContext,
        )
    })?;
    let discovery = graph.discovery();
    let mut result = Vec::new();
    for (node, normalized) in discovery.nodes().iter().zip(graph.normalized_nodes()) {
        let Some(table) = &node.manifest().native else {
            continue;
        };
        let root = node
            .root()
            .ok_or_else(|| {
                native_error(
                    "native code needs a package captured from a directory",
                    NativeReason::UnsupportedContext,
                )
            })?
            .to_path_buf();
        let own: BTreeMap<String, FileIdentity> = node
            .native()
            .iter()
            .map(|file| {
                (
                    file.path().as_str().to_string(),
                    FileIdentity {
                        length: file.length(),
                        digest: file.digest().clone(),
                    },
                )
            })
            .collect();
        let mut dependencies = BTreeMap::new();
        let mut dependency_roots = BTreeMap::new();
        for edge in discovery
            .edges()
            .iter()
            .filter(|edge| edge.from() == node.id())
        {
            let child = &discovery.nodes()[edge.to().number() as usize];
            let alias = edge.alias().as_str().to_string();
            for (path, identity) in identity_files(child) {
                dependencies.insert((alias.clone(), path), identity);
            }
            if let Some(child_root) = child.root() {
                dependency_roots.insert(alias, child_root.to_path_buf());
            }
        }
        for path in &table.declarations {
            let bytes = node
                .native()
                .iter()
                .find(|file| file.path().as_str() == path)
                .and_then(|file| file.source())
                .map(|snapshot| snapshot.text().as_bytes().to_vec())
                .ok_or_else(|| {
                    native_error(
                        format!("{path} is not a captured native declaration"),
                        NativeReason::InputsMissing,
                    )
                })?;
            let (declaration, digest) = Declaration::read(&bytes).map_err(from_native)?;
            if !node
                .manifest()
                .modules
                .contains_key(&declaration.owner_module)
            {
                return Err(native_error(
                    format!(
                        "declaration {path} names owner module {}, which this package does not map",
                        declaration.owner_module
                    ),
                    NativeReason::InvalidConfiguration,
                ));
            }
            let listed = |relative: &String| table.inputs.contains(relative);
            for referenced in declaration
                .recipe_paths
                .iter()
                .chain([&declaration.license_inventory_path])
            {
                if !listed(referenced) {
                    return Err(native_error(
                        format!(
                            "declaration {path} references {referenced}, which [native].inputs does not list"
                        ),
                        NativeReason::InputsMissing,
                    ));
                }
            }
            let mut closure_rows = Vec::with_capacity(declaration.native_inputs.len());
            for input in &declaration.native_inputs {
                let identity = match &input.location {
                    InputLocation::Own { path } => own.get(path),
                    InputLocation::Dependency { alias, path } => {
                        dependencies.get(&(alias.clone(), path.clone()))
                    }
                };
                let identity = identity.ok_or_else(|| {
                    native_error(
                        format!(
                            "declaration {path} input {} names a file that is not a declared input",
                            input.key
                        ),
                        NativeReason::InputsMissing,
                    )
                })?;
                closure_rows.push((input, identity.digest.clone()));
            }
            closure_rows.sort_by(|left, right| left.0.key.cmp(&right.0.key));
            let rows: Vec<ClosureRow<'_>> = closure_rows
                .iter()
                .map(|(input, digest)| ClosureRow {
                    key: &input.key,
                    kind: input.kind,
                    digest,
                    dependency_keys: &input.dependency_keys,
                    target: &input.target,
                    license_record: &input.license_record,
                })
                .collect();
            let closure = encode_with_digest(&rows, MAX_DECLARATION_BYTES)
                .map_err(from_native)?
                .1;
            let prerequisites =
                encode_with_digest(&declaration.prerequisites, MAX_DECLARATION_BYTES)
                    .map_err(from_native)?
                    .1;
            let mut recipes = Vec::with_capacity(declaration.recipe_paths.len());
            for recipe_path in &declaration.recipe_paths {
                let recipe_bytes = node
                    .read_native(recipe_path, MAX_RECIPE_BYTES)
                    .map_err(|detail| native_error(detail, NativeReason::Integrity))?;
                let (recipe, digest) = Recipe::read(&recipe_bytes).map_err(from_native)?;
                recipes.push(NativeRecipe {
                    path: recipe_path.clone(),
                    recipe,
                    digest,
                });
            }
            result.push(NativeDeclaration {
                bytes,
                root: root.clone(),
                owner: ModuleId {
                    owner: ModuleOwner::Local {
                        instance: normalized.instance_digest().clone(),
                    },
                    domain: declaration.owner_module.clone(),
                },
                path: path.clone(),
                declaration,
                digest,
                recipes,
                own: own.clone(),
                dependencies: dependencies.clone(),
                dependency_roots: dependency_roots.clone(),
                closure,
                prerequisites,
            });
        }
    }
    Ok(result)
}

/// Expand one recipe of a declaration under the package's configuration and
/// the host's composition tools.
pub fn plan(
    package: &Package,
    declaration: &NativeDeclaration,
    recipe: &NativeRecipe,
    tools: &BTreeMap<String, Digest>,
) -> Result<(ExecutablePlan, Digest), Diagnostic> {
    let configuration = package.configuration().ok_or_else(|| {
        native_error(
            "native planning needs a configured package",
            NativeReason::UnsupportedContext,
        )
    })?;
    let plan = expand(&PlanInputs {
        recipe: &recipe.recipe,
        recipe_digest: &recipe.digest,
        configuration_digest: configuration.digest(),
        target: &configuration.record().target,
        owner: &declaration.owner,
        own: &declaration.own,
        dependencies: &declaration.dependencies,
        tools,
        generated_bindings: &[],
    })
    .map_err(from_native)?;
    let (_, digest) = plan.encode().map_err(from_native)?;
    Ok((plan, digest))
}
