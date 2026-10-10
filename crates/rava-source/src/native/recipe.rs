//! Design 65 section 5: inert authored recipes and the rules they must meet
//! before any plan is derived from them.
use super::*;
use crate::package_identity::{Alias, Digest};
use std::collections::{BTreeMap, BTreeSet};

pub const RECIPE_SCHEMA: &str = "rava.native.recipe";
pub const MAX_RECIPE_BYTES: usize = 1024 * 1024;
pub const MAX_STEPS: usize = 256;
pub const MAX_STEP_ARGUMENTS: usize = 4096;
pub const MAX_STRING_BYTES: usize = 4096;
pub const MAX_ENVIRONMENT_ENTRIES: usize = 128;
pub const MAX_ENVIRONMENT_BYTES: usize = 64 * 1024;
pub const MAX_CARGO_SELECTORS: usize = 128;
pub const MAX_RECIPE_OUTPUTS: usize = 4096;

/// The registered tool kinds of `native-host-v1` (Design 65 section 5).
pub const TOOL_KINDS: [&str; 6] = ["ar", "cargo", "cc", "cxx", "ranlib", "rustc"];

/// Environment names the host sets or forbids (Design 110, decision 6). Any
/// name beginning with `CARGO_`, `RUSTC_`, `DYLD_` or `LD_` is reserved too,
/// so a recipe cannot reconfigure Cargo, rustc or the dynamic loader.
pub const RESERVED_ENVIRONMENT: [&str; 16] = [
    "AR",
    "CARGO",
    "CARGO_HOME",
    "CARGO_TARGET_DIR",
    "CC",
    "CXX",
    "HOME",
    "LANG",
    "LC_ALL",
    "PATH",
    "RANLIB",
    "RUSTC",
    "RUSTDOCFLAGS",
    "RUSTFLAGS",
    "SDKROOT",
    "TMPDIR",
];
pub fn reserved_environment(name: &str) -> bool {
    RESERVED_ENVIRONMENT.contains(&name)
        || name == "TZ"
        || ["CARGO_", "RUSTC_", "DYLD_", "LD_"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub schema: String,
    pub version: u64,
    pub key: String,
    pub target: String,
    pub engines: Vec<String>,
    pub steps: Vec<Step>,
    pub outputs: Vec<Output>,
    pub limits: BuildLimits,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub key: String,
    pub after: Vec<String>,
    pub tool: String,
    pub arguments: Vec<Argument>,
    pub cwd: String,
    pub inputs: Vec<InputRef>,
    pub outputs: Vec<String>,
    pub environment: Vec<EnvironmentEntry>,
    #[serde(deserialize_with = "present")]
    pub cargo: Option<CargoClosure>,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentEntry {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Argument {
    Literal(String),
    Input(InputRef),
    Output(String),
    Tool(String),
    GeneratedBindings(String),
}

/// `{own: path}`, `{dependency: Alias, path}` or `{step: key, path}`.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(untagged)]
pub enum InputRef {
    Own(OwnInput),
    Dependency(DependencyInput),
    Step(StepInput),
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnInput {
    pub own: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependencyInput {
    pub dependency: String,
    pub path: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepInput {
    pub step: String,
    pub path: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CargoClosure {
    pub manifest: InputRef,
    pub lock: InputRef,
    pub vendor_index: InputRef,
    pub packages: Vec<String>,
    pub features: Vec<String>,
    pub default_features: bool,
    pub selected_packages: Vec<SelectedPackage>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PackageRole {
    Target,
    Build,
    ProcMacro,
}
impl PackageRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Target => "target",
            Self::Build => "build",
            Self::ProcMacro => "proc-macro",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedPackage {
    pub name: String,
    pub version: String,
    pub source_digest: Digest,
    pub role: PackageRole,
    pub features: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutputKind {
    StaticArchive,
    Object,
    Data,
    /// An arm64 Mach-O executable; only host-generated compositions publish one.
    Executable,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
    pub path: String,
    pub kind: OutputKind,
    pub max_bytes: u64,
}

impl InputRef {
    fn check(&self) -> Result<(), NativeError> {
        match self {
            Self::Own(input) => check(relative_path(&input.own), || {
                format!(
                    "input path {:?} is not a contained relative path",
                    input.own
                )
            }),
            Self::Dependency(input) => {
                check(Alias::parse(&input.dependency).is_ok(), || {
                    format!("dependency alias {:?} is invalid", input.dependency)
                })?;
                check(relative_path(&input.path), || {
                    format!(
                        "input path {:?} is not a contained relative path",
                        input.path
                    )
                })
            }
            Self::Step(input) => {
                check(record_key(&input.step), || {
                    format!("step key {:?} is invalid", input.step)
                })?;
                check(relative_path(&input.path), || {
                    format!(
                        "input path {:?} is not a contained relative path",
                        input.path
                    )
                })
            }
        }
    }
}

fn environment_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= MAX_STRING_BYTES
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// A Cargo package or feature selector: no glob, whitespace or comma.
fn cargo_selector(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_STRING_BYTES
        && text.bytes().all(|b| {
            b.is_ascii_graphic() && !matches!(b, b'*' | b'?' | b'[' | b']' | b'{' | b'}' | b',')
        })
}

impl Recipe {
    /// Read and check one authored recipe. The digest is the SHA-256 of its
    /// canonical bytes, the value Design 61 stores in `Recipe.build_plan`.
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (recipe, digest): (Self, Digest) = read_record(bytes, MAX_RECIPE_BYTES, RECIPE_SCHEMA)?;
        recipe.check()?;
        Ok((recipe, digest))
    }

    pub fn check(&self) -> Result<(), NativeError> {
        check(record_key(&self.key), || {
            format!("recipe key {:?} is invalid", self.key)
        })?;
        check(
            !self.target.is_empty() && self.target.len() <= 128 && self.target.is_ascii(),
            || "recipe target is invalid".into(),
        )?;
        check(self.engines == ["native", "reference"], || {
            "a recipe serves both engines: engines must be [\"native\", \"reference\"]".into()
        })?;
        self.limits.check()?;
        check(
            !self.steps.is_empty() && self.steps.len() <= MAX_STEPS,
            || format!("a recipe has 1 to {MAX_STEPS} steps"),
        )?;
        check(self.steps.len() as u64 <= self.limits.steps, || {
            format!(
                "the recipe has {} steps; its limit allows {}",
                self.steps.len(),
                self.limits.steps
            )
        })?;
        check(self.steps.len() as u64 <= self.limits.processes, || {
            "every step starts at least one process; processes is below the step count".into()
        })?;
        let mut index = BTreeMap::new();
        for (position, step) in self.steps.iter().enumerate() {
            check(record_key(&step.key), || {
                format!("step key {:?} is invalid", step.key)
            })?;
            check(index.insert(step.key.as_str(), position).is_none(), || {
                format!("step key {:?} is repeated", step.key)
            })?;
        }
        let order = self.order(&index)?;
        let predecessors = self.predecessors(&index, &order);
        let mut writers: BTreeMap<&str, &str> = BTreeMap::new();
        for step in &self.steps {
            for path in &step.outputs {
                check(relative_path(path), || {
                    format!("output path {path:?} is not a contained relative path")
                })?;
                check(writers.insert(path, &step.key).is_none(), || {
                    format!("output {path:?} has more than one writer")
                })?;
            }
        }
        for step in &self.steps {
            self.check_step(step, &predecessors[index[step.key.as_str()]], &writers)?;
        }
        check(
            !self.outputs.is_empty() && self.outputs.len() <= MAX_RECIPE_OUTPUTS,
            || format!("a recipe publishes 1 to {MAX_RECIPE_OUTPUTS} outputs"),
        )?;
        let mut published = BTreeSet::new();
        let mut total: u64 = 0;
        for output in &self.outputs {
            check(writers.contains_key(output.path.as_str()), || {
                format!(
                    "published output {:?} is not written by any step",
                    output.path
                )
            })?;
            check(published.insert(output.path.as_str()), || {
                format!("published output {:?} is repeated", output.path)
            })?;
            check(
                output.max_bytes > 0 && output.max_bytes <= self.limits.output_bytes,
                || format!("output {:?} needs 1..=output_bytes max_bytes", output.path),
            )?;
            total = total.saturating_add(output.max_bytes);
        }
        check(total <= self.limits.output_bytes, || {
            "published outputs together exceed output_bytes".into()
        })
    }

    /// Steps in dependency order, ties broken by key (Design 65: sorted-key
    /// dependency order). Rejects unknown, repeated and cyclic `after` keys.
    fn order(&self, index: &BTreeMap<&str, usize>) -> Result<Vec<usize>, NativeError> {
        let mut waiting = vec![0usize; self.steps.len()];
        let mut followers = vec![Vec::new(); self.steps.len()];
        for (position, step) in self.steps.iter().enumerate() {
            check(sorted_unique(&step.after), || {
                format!("step {:?} must list after keys sorted and unique", step.key)
            })?;
            for key in &step.after {
                let &before = index.get(key.as_str()).ok_or_else(|| {
                    invalid(format!(
                        "step {:?} waits for unknown step {key:?}",
                        step.key
                    ))
                })?;
                check(before != position, || {
                    format!("step {:?} cannot wait for itself", step.key)
                })?;
                waiting[position] += 1;
                followers[before].push(position);
            }
        }
        let mut ready: BTreeSet<(&str, usize)> = self
            .steps
            .iter()
            .enumerate()
            .filter(|(position, _)| waiting[*position] == 0)
            .map(|(position, step)| (step.key.as_str(), position))
            .collect();
        let mut order = Vec::with_capacity(self.steps.len());
        while let Some(first) = ready.pop_first() {
            order.push(first.1);
            for &next in &followers[first.1] {
                waiting[next] -= 1;
                if waiting[next] == 0 {
                    ready.insert((self.steps[next].key.as_str(), next));
                }
            }
        }
        check(order.len() == self.steps.len(), || {
            "recipe steps wait for each other in a cycle".into()
        })?;
        Ok(order)
    }

    /// The transitive predecessors of each step.
    fn predecessors(&self, index: &BTreeMap<&str, usize>, order: &[usize]) -> Vec<BTreeSet<usize>> {
        let mut result = vec![BTreeSet::new(); self.steps.len()];
        for &position in order {
            let mut all = BTreeSet::new();
            for key in &self.steps[position].after {
                let before = index[key.as_str()];
                all.insert(before);
                all.extend(result[before].iter().copied());
            }
            result[position] = all;
        }
        result
    }

    /// Steps in execution order.
    pub fn execution_order(&self) -> Vec<&Step> {
        let index: BTreeMap<&str, usize> = self
            .steps
            .iter()
            .enumerate()
            .map(|(position, step)| (step.key.as_str(), position))
            .collect();
        self.order(&index)
            .expect("checked recipe")
            .into_iter()
            .map(|position| &self.steps[position])
            .collect()
    }

    fn check_step(
        &self,
        step: &Step,
        predecessors: &BTreeSet<usize>,
        writers: &BTreeMap<&str, &str>,
    ) -> Result<(), NativeError> {
        let key = &step.key;
        check(TOOL_KINDS.contains(&step.tool.as_str()), || {
            format!("step {key:?} uses unregistered tool {:?}", step.tool)
        })?;
        check(step.cwd == "." || relative_path(&step.cwd), || {
            format!("step {key:?} cwd must be \".\" or a contained relative path")
        })?;
        check(step.arguments.len() <= MAX_STEP_ARGUMENTS, || {
            format!("step {key:?} has more than {MAX_STEP_ARGUMENTS} arguments")
        })?;
        let mut inputs = BTreeSet::new();
        for input in &step.inputs {
            input.check()?;
            check(inputs.insert(input), || {
                format!("step {key:?} lists an input twice")
            })?;
            if let InputRef::Step(intermediate) = input {
                let producer = writers.get(intermediate.path.as_str()).copied();
                check(producer == Some(intermediate.step.as_str()), || {
                    format!(
                        "step {key:?} reads {:?}, which step {:?} does not write",
                        intermediate.path, intermediate.step
                    )
                })?;
                let position = self
                    .steps
                    .iter()
                    .position(|s| s.key == intermediate.step)
                    .expect("producer exists");
                check(predecessors.contains(&position), || {
                    format!(
                        "step {key:?} reads output of {:?} without waiting for it",
                        intermediate.step
                    )
                })?;
            }
        }
        let outputs: BTreeSet<&str> = step.outputs.iter().map(String::as_str).collect();
        for argument in &step.arguments {
            match argument {
                Argument::Literal(text) => check(public_text(text), || {
                    format!("step {key:?} has a literal argument with NUL or over 4,096 bytes")
                })?,
                Argument::Input(input) => check(inputs.contains(input), || {
                    format!("step {key:?} passes an input it does not list")
                })?,
                Argument::Output(path) => check(outputs.contains(path.as_str()), || {
                    format!("step {key:?} passes output {path:?} it does not declare")
                })?,
                Argument::Tool(tool) => check(TOOL_KINDS.contains(&tool.as_str()), || {
                    format!("step {key:?} names unregistered tool {tool:?}")
                })?,
                Argument::GeneratedBindings(kind) => check(kind == "rust", || {
                    format!("step {key:?} asks for unknown generated bindings {kind:?}")
                })?,
            }
        }
        check(step.environment.len() <= MAX_ENVIRONMENT_ENTRIES, || {
            format!("step {key:?} has more than {MAX_ENVIRONMENT_ENTRIES} environment entries")
        })?;
        let mut names = BTreeSet::new();
        let mut bytes = 0usize;
        for entry in &step.environment {
            check(environment_name(&entry.name), || {
                format!("step {key:?} environment name {:?} is invalid", entry.name)
            })?;
            check(!reserved_environment(&entry.name), || {
                format!(
                    "step {key:?} sets {:?}, which the host reserves",
                    entry.name
                )
            })?;
            check(public_text(&entry.value), || {
                format!("step {key:?} environment value has NUL or over 4,096 bytes")
            })?;
            check(names.insert(entry.name.as_str()), || {
                format!("step {key:?} sets {:?} twice", entry.name)
            })?;
            bytes = bytes.saturating_add(entry.name.len() + entry.value.len());
        }
        check(bytes <= MAX_ENVIRONMENT_BYTES, || {
            format!("step {key:?} environment exceeds 64 KiB")
        })?;
        match (&step.cargo, step.tool.as_str()) {
            (Some(cargo), "cargo") => {
                check(step.arguments.is_empty(), || {
                    format!("cargo step {key:?} takes no arguments; the host owns its invocation")
                })?;
                for reference in [&cargo.manifest, &cargo.lock, &cargo.vendor_index] {
                    check(inputs.contains(reference), || {
                        format!(
                            "cargo step {key:?} must list its manifest, lock and vendor index as inputs"
                        )
                    })?;
                }
                for (name, selectors) in
                    [("packages", &cargo.packages), ("features", &cargo.features)]
                {
                    check(
                        selectors.len() <= MAX_CARGO_SELECTORS && sorted_unique(selectors),
                        || {
                            format!(
                                "cargo step {key:?} {name} must be sorted, unique and at most 128"
                            )
                        },
                    )?;
                    check(selectors.iter().all(|s| cargo_selector(s)), || {
                        format!("cargo step {key:?} {name} contains an invalid selector")
                    })?;
                }
                check(sorted_unique(&cargo.selected_packages), || {
                    format!("cargo step {key:?} selected_packages must be sorted and unique")
                })?;
                for package in &cargo.selected_packages {
                    check(
                        cargo_selector(&package.name) && cargo_selector(&package.version),
                        || format!("cargo step {key:?} selects an invalid package"),
                    )?;
                    check(
                        sorted_unique(&package.features)
                            && package.features.iter().all(|f| cargo_selector(f)),
                        || format!("cargo step {key:?} package features must be sorted and unique"),
                    )?;
                }
                Ok(())
            }
            (None, "cargo") => Err(invalid(format!(
                "cargo step {key:?} needs its cargo closure"
            ))),
            (Some(_), _) => Err(invalid(format!(
                "step {key:?} has a cargo closure but is not a cargo step"
            ))),
            (None, _) => Ok(()),
        }
    }
}

pub const VENDOR_INDEX_SCHEMA: &str = "rava.native.vendor-index";

/// One vendored registry package: its name, version and Cargo.lock checksum.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VendoredPackage {
    pub name: String,
    pub version: String,
    pub checksum: Digest,
}

/// The file a Cargo step's `vendor_index` names (Design 110, implementation
/// notes). Its directory is the vendored source root; each package lives in
/// `<name>-<version>/` with Cargo's `.cargo-checksum.json`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VendorIndex {
    pub schema: String,
    pub version: u64,
    pub packages: Vec<VendoredPackage>,
}
impl VendorIndex {
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (index, digest): (Self, Digest) =
            read_record(bytes, MAX_RECIPE_BYTES, VENDOR_INDEX_SCHEMA)?;
        check(sorted_unique(&index.packages), || {
            "vendor index packages must be sorted and unique".into()
        })?;
        check(
            index
                .packages
                .iter()
                .all(|package| cargo_selector(&package.name) && cargo_selector(&package.version)),
            || "vendor index names an invalid package".into(),
        )?;
        Ok((index, digest))
    }
}
