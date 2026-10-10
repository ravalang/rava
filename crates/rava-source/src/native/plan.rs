//! Design 65 section 5: a recipe expanded into its exact executable plan.
//! Inputs become verified object digests and staging paths; tools become
//! inventory keys and digests. A plan contains no Descriptor or Admission
//! digest, so neither feeds back into its identity.
use super::*;
use crate::package_identity::{Digest, ModuleId};
use std::collections::{BTreeMap, BTreeSet};

pub const PLAN_SCHEMA: &str = "rava.native.execution-plan";
pub const MAX_PLAN_BYTES: usize = 4 * 1024 * 1024;

/// Where staged objects live, relative to a build's private staging root.
pub const STAGING_INPUTS_OWN: &str = "inputs/own";
pub const STAGING_INPUTS_DEPENDENCY: &str = "inputs/dependency";
pub const STAGING_WORK: &str = "work";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutablePlan {
    pub schema: String,
    pub version: u64,
    pub recipe_digest: Digest,
    pub configuration_digest: Digest,
    pub owner: ModuleId,
    pub input_inventory_digest: Digest,
    pub generated_bindings_digest: Digest,
    pub tool_inventory_digest: Digest,
    pub steps: Vec<ExpandedStep>,
    pub limits: BuildLimits,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpandedStep {
    pub key: String,
    pub after: Vec<String>,
    pub tool: ToolRef,
    pub argv: Vec<ExpandedArgument>,
    pub cwd: String,
    pub environment: Vec<EnvironmentEntry>,
    pub inputs: Vec<StagedInput>,
    pub outputs: Vec<String>,
    #[serde(deserialize_with = "present")]
    pub cargo: Option<ExpandedCargo>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolRef {
    pub key: String,
    pub digest: Digest,
}

/// A staged object with its verified digest, an intermediate output that an
/// earlier step writes during the build, or a whole host-verified tree (the
/// adapter SDK closure of a composition, Design 111) staged from its inventory.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StagedInput {
    Object(StagedObject),
    Intermediate(StagedIntermediate),
    Tree(StagedTree),
}
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedTree {
    pub path: String,
    pub inventory: Digest,
}
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedObject {
    pub path: String,
    pub digest: Digest,
}
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedIntermediate {
    pub path: String,
    pub step: String,
}
impl StagedInput {
    pub fn path(&self) -> &str {
        match self {
            Self::Object(object) => &object.path,
            Self::Intermediate(intermediate) => &intermediate.path,
            Self::Tree(tree) => &tree.path,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpandedArgument {
    Literal(String),
    Input(StagedInput),
    Output(String),
    Tool(ToolRef),
    GeneratedBindings(Digest),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpandedCargo {
    pub manifest: StagedInput,
    pub lock: StagedInput,
    pub vendor_index: StagedInput,
    pub packages: Vec<String>,
    pub features: Vec<String>,
    pub default_features: bool,
    pub selected_packages: Vec<SelectedPackage>,
}

/// The verified bytes of one input: its length and SHA-256.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct FileIdentity {
    pub length: u64,
    pub digest: Digest,
}

/// One row of a path/length/digest inventory (the form of Design 61's
/// `source_manifest`). Its digest is the SHA-256 of the canonical, sorted list.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryRow {
    pub path: String,
    pub length: u64,
    pub digest: Digest,
}
/// The digest of a plan's tool inventory: sorted `{key, digest}` rows.
pub fn tool_inventory_digest(tools: &BTreeMap<String, Digest>) -> Digest {
    let rows: Vec<ToolRef> = tools
        .iter()
        .map(|(key, digest)| ToolRef {
            key: key.clone(),
            digest: digest.clone(),
        })
        .collect();
    encode_with_digest(&rows, usize::MAX)
        .expect("tool inventory")
        .1
}
pub fn inventory_digest(rows: &[InventoryRow]) -> Digest {
    debug_assert!(sorted_unique(rows));
    encode_with_digest(&rows, usize::MAX).expect("inventory").1
}

/// Everything plan expansion reads. Every map holds already verified bytes.
pub struct PlanInputs<'a> {
    pub recipe: &'a Recipe,
    pub recipe_digest: &'a Digest,
    pub configuration_digest: &'a Digest,
    /// The selected configuration's target.
    pub target: &'a str,
    pub owner: &'a ModuleId,
    /// The owning package's declared native inputs, by relative path.
    pub own: &'a BTreeMap<String, FileIdentity>,
    /// Direct dependencies' declared files, by alias and relative path.
    pub dependencies: &'a BTreeMap<(String, String), FileIdentity>,
    /// Tool kind to inventory digest: `cargo` and `rustc` both name the Rust
    /// toolchain inventory; the other kinds name their native tool inventory.
    pub tools: &'a BTreeMap<String, Digest>,
    /// The generated Rust bindings inventory. Empty until WP05d.
    pub generated_bindings: &'a [InventoryRow],
}

/// The tools a step uses: its own tool, every `{tool}` argument and, for Cargo
/// and rustc steps, the compiler and the `cc` linker they start.
pub fn step_tools(step: &Step) -> BTreeSet<&str> {
    let mut tools = BTreeSet::from([step.tool.as_str()]);
    for argument in &step.arguments {
        if let Argument::Tool(tool) = argument {
            tools.insert(tool.as_str());
        }
    }
    match step.tool.as_str() {
        // Build scripts compile C with cc and archive it with ar (cc-rs).
        "cargo" => tools.extend(["rustc", "cc", "ar"]),
        "rustc" => {
            tools.insert("cc");
        }
        _ => {}
    }
    tools
}

pub fn staged_path(input: &InputRef) -> String {
    match input {
        InputRef::Own(own) => format!("{STAGING_INPUTS_OWN}/{}", own.own),
        InputRef::Dependency(d) => {
            format!("{STAGING_INPUTS_DEPENDENCY}/{}/{}", d.dependency, d.path)
        }
        InputRef::Step(s) => format!("{STAGING_WORK}/{}", s.path),
    }
}

/// Expand a checked recipe into its plan. Refuses a target the configuration
/// does not select, a missing input or tool, and generated bindings that do
/// not exist.
pub fn expand(inputs: &PlanInputs<'_>) -> Result<ExecutablePlan, NativeError> {
    let recipe = inputs.recipe;
    if recipe.target != inputs.target {
        return Err(NativeError::new(
            NativeReason::UnsupportedContext,
            format!(
                "recipe {:?} targets {}, but the configuration selects {}",
                recipe.key, recipe.target, inputs.target
            ),
        ));
    }
    let mut inventory: BTreeMap<String, InventoryRow> = BTreeMap::new();
    let mut tools_used: BTreeMap<String, Digest> = BTreeMap::new();
    let bindings_digest = inventory_digest(inputs.generated_bindings);
    let stage = |input: &InputRef,
                 inventory: &mut BTreeMap<String, InventoryRow>|
     -> Result<StagedInput, NativeError> {
        let path = staged_path(input);
        let identity = match input {
            InputRef::Own(own) => inputs.own.get(&own.own),
            InputRef::Dependency(d) => inputs
                .dependencies
                .get(&(d.dependency.clone(), d.path.clone())),
            InputRef::Step(s) => {
                return Ok(StagedInput::Intermediate(StagedIntermediate {
                    path,
                    step: s.step.clone(),
                }));
            }
        };
        let identity = identity.ok_or_else(|| {
            NativeError::new(
                NativeReason::InputsMissing,
                format!(
                    "recipe {:?} reads {path}, which is not a declared native input",
                    recipe.key
                ),
            )
        })?;
        inventory.insert(
            path.clone(),
            InventoryRow {
                path: path.clone(),
                length: identity.length,
                digest: identity.digest.clone(),
            },
        );
        Ok(StagedInput::Object(StagedObject {
            path,
            digest: identity.digest.clone(),
        }))
    };
    let tool =
        |key: &str, tools_used: &mut BTreeMap<String, Digest>| -> Result<ToolRef, NativeError> {
            let digest = inputs.tools.get(key).ok_or_else(|| {
                NativeError::new(
                    NativeReason::InputsMissing,
                    format!(
                        "recipe {:?} uses tool {key}, which the configuration does not provide",
                        recipe.key
                    ),
                )
            })?;
            tools_used.insert(key.to_string(), digest.clone());
            Ok(ToolRef {
                key: key.to_string(),
                digest: digest.clone(),
            })
        };
    let mut steps = Vec::with_capacity(recipe.steps.len());
    for step in &recipe.steps {
        for key in step_tools(step) {
            tool(key, &mut tools_used)?;
        }
        let step_inputs = step
            .inputs
            .iter()
            .map(|input| stage(input, &mut inventory))
            .collect::<Result<Vec<_>, _>>()?;
        let mut argv = Vec::with_capacity(step.arguments.len());
        for argument in &step.arguments {
            argv.push(match argument {
                Argument::Literal(text) => ExpandedArgument::Literal(text.clone()),
                Argument::Input(input) => ExpandedArgument::Input(stage(input, &mut inventory)?),
                Argument::Output(path) => ExpandedArgument::Output(format!("{STAGING_WORK}/{path}")),
                Argument::Tool(key) => ExpandedArgument::Tool(tool(key, &mut tools_used)?),
                Argument::GeneratedBindings(_) => {
                    if inputs.generated_bindings.is_empty() {
                        return Err(NativeError::new(
                            NativeReason::InputsMissing,
                            format!(
                                "recipe {:?} asks for generated Rust bindings; they come from the adapter SDK (WP05d)",
                                recipe.key
                            ),
                        ));
                    }
                    ExpandedArgument::GeneratedBindings(bindings_digest.clone())
                }
            });
        }
        let cargo = match &step.cargo {
            None => None,
            Some(cargo) => Some(ExpandedCargo {
                manifest: stage(&cargo.manifest, &mut inventory)?,
                lock: stage(&cargo.lock, &mut inventory)?,
                vendor_index: stage(&cargo.vendor_index, &mut inventory)?,
                packages: cargo.packages.clone(),
                features: cargo.features.clone(),
                default_features: cargo.default_features,
                selected_packages: cargo.selected_packages.clone(),
            }),
        };
        steps.push(ExpandedStep {
            key: step.key.clone(),
            after: step.after.clone(),
            tool: tool(&step.tool, &mut tools_used)?,
            argv,
            cwd: if step.cwd == "." {
                STAGING_WORK.to_string()
            } else {
                format!("{STAGING_WORK}/{}", step.cwd)
            },
            environment: step.environment.clone(),
            inputs: step_inputs,
            outputs: step
                .outputs
                .iter()
                .map(|path| format!("{STAGING_WORK}/{path}"))
                .collect(),
            cargo,
        });
    }
    let rows: Vec<InventoryRow> = inventory.into_values().collect();
    Ok(ExecutablePlan {
        schema: PLAN_SCHEMA.into(),
        version: 1,
        recipe_digest: inputs.recipe_digest.clone(),
        configuration_digest: inputs.configuration_digest.clone(),
        owner: inputs.owner.clone(),
        input_inventory_digest: inventory_digest(&rows),
        generated_bindings_digest: bindings_digest,
        tool_inventory_digest: tool_inventory_digest(&tools_used),
        steps,
        limits: recipe.limits,
    })
}

impl ExecutablePlan {
    pub fn encode(&self) -> Result<(Vec<u8>, Digest), NativeError> {
        encode_with_digest(self, MAX_PLAN_BYTES)
    }
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        read_record(bytes, MAX_PLAN_BYTES, PLAN_SCHEMA)
    }
    /// Distinct staged trees, sorted by staging path.
    pub fn trees(&self) -> Vec<&StagedTree> {
        let mut seen: BTreeMap<&str, &StagedTree> = BTreeMap::new();
        for step in &self.steps {
            for input in &step.inputs {
                if let StagedInput::Tree(tree) = input {
                    seen.entry(tree.path.as_str()).or_insert(tree);
                }
            }
        }
        seen.into_values().collect()
    }
    /// Distinct staged objects with their digests, sorted by staging path.
    pub fn objects(&self) -> Vec<&StagedObject> {
        let mut seen: BTreeMap<&str, &StagedObject> = BTreeMap::new();
        for object in self.steps.iter().flat_map(step_objects) {
            seen.entry(object.path.as_str()).or_insert(object);
        }
        seen.into_values().collect()
    }
}

fn step_objects(step: &ExpandedStep) -> impl Iterator<Item = &StagedObject> {
    let arguments = step.argv.iter().filter_map(|argument| match argument {
        ExpandedArgument::Input(input) => Some(input),
        _ => None,
    });
    let cargo = step
        .cargo
        .iter()
        .flat_map(|cargo| [&cargo.manifest, &cargo.lock, &cargo.vendor_index]);
    step.inputs
        .iter()
        .chain(arguments)
        .chain(cargo)
        .filter_map(|input| match input {
            StagedInput::Object(object) => Some(object),
            StagedInput::Intermediate(_) | StagedInput::Tree(_) => None,
        })
}
