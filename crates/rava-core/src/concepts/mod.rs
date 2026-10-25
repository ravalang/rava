//! Concrete concept contracts checked before execution or native generation.
use crate::source_ownership::{SourceFunctionOrigin, SourceOwnershipTable};
use crate::{
    CollectionOp, Function, FunctionId, RecordType, Type, TypeMetadata, VariantType,
    VerificationError, VerifiedProgram, err, verification::Check as V,
};
use rava_source::{SourceSnapshot, identity::SymbolKey};
use std::{collections::BTreeMap, sync::Arc};
mod access;
mod catalog;
pub mod lowering;
pub use catalog::existing_type_permissions;
mod plans;
pub mod registration;
mod safety;
pub use safety::{derive_layout_safety, derive_schema_safety};
pub mod templates;
mod verify;

/// Bounded storage for concept facts and their retained source ownership.
pub const MAX_CONCEPT_METADATA_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberAccess {
    Public,
    Owner,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepresentationAccess {
    Ordinary { fields: Vec<MemberAccess> },
    Closed,
    RuntimeOnly,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Construction {
    Public,
    Owner,
    RuntimeOnly,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComparisonSemantics {
    None,
    Structural,
    ExistingBuiltin {
        contract: SymbolKey,
    },
    EqualityKey {
        function: Option<FunctionId>,
        result: Type,
    },
    OrderedKey {
        function: Option<FunctionId>,
        result: Type,
    },
}
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum TransferSafety {
    Guaranteed,
    InspectValue,
    Forbidden,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConcreteSafety {
    pub copyable: bool,
    pub comparison_safe: bool,
    pub transferable: TransferSafety,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeSemantics {
    pub access: RepresentationAccess,
    pub construction: Construction,
    pub comparison: ComparisonSemantics,
    pub safety: ConcreteSafety,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ComparisonCapability {
    Equality,
    Order,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PlanId(pub usize);
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerRule {
    Record,
    Variant,
    List,
    Set,
    Dictionary,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComparisonPlan {
    pub ty: Type,
    pub capability: ComparisonCapability,
    pub kind: PlanKind,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanKind {
    None,
    Legacy,
    Structural {
        children: Vec<PlanId>,
        rule: ContainerRule,
    },
    SelectedKey {
        function: FunctionId,
        result: Type,
        result_plan: PlanId,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HelperOperation {
    Equality,
    Order,
    Collection(CollectionOp),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelperRecipe {
    pub version: u32,
    pub operation: HelperOperation,
    pub types: Vec<Type>,
    pub plans: Vec<PlanId>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoweringKind {
    Prelude {
        operation: String,
    },
    ClosureConstruct {
        case: usize,
    },
    ClosureDispatch,
    RuleCheck {
        rule: SymbolKey,
        fingerprint: String,
        label: String,
        case: usize,
        must: bool,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoweringRecipe {
    pub version: u32,
    pub kind: LoweringKind,
    pub types: Vec<Type>,
    pub targets: Vec<FunctionId>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeneratedRecipe {
    Comparison(HelperRecipe),
    ExistingLowering(LoweringRecipe),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FunctionOrigin {
    Source(SourceFunctionOrigin),
    Generated { recipe: GeneratedRecipe },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceRepresentation {
    Ordinary,
    Closed,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceMember {
    pub name: String,
    pub access: MemberAccess,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceRequirement {
    /// Original owning type parameter ordinal, after the selected key's substitution.
    pub argument: usize,
    pub capability: ComparisonCapability,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceComparison {
    None,
    Structural,
    EqualityKey {
        function: SymbolKey,
        /// Generic key result expressed in the owning type's parameter ordinals.
        result: rava_source::identity::InlineType,
        substitution: Vec<usize>,
        requirements: Vec<SourceRequirement>,
    },
    OrderedKey {
        function: SymbolKey,
        result: rava_source::identity::InlineType,
        substitution: Vec<usize>,
        requirements: Vec<SourceRequirement>,
    },
}
/// Original frontend facts, shared by every concrete specialization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceConcept {
    pub declaration: SymbolKey,
    pub public: bool,
    pub type_parameters: usize,
    pub members: Vec<SourceMember>,
    pub representation: SourceRepresentation,
    pub comparison: SourceComparison,
}
#[derive(Clone, Debug)]
pub struct ConceptInput {
    pub ownership: Arc<SourceOwnershipTable>,
    pub source_concepts: Vec<SourceConcept>,
    /// Exact FunctionId order. Every source specialization has one distinct origin tuple.
    pub function_origins: Vec<FunctionOrigin>,
    /// Two rows per concrete type, including scalar types: equality and order.
    pub comparison_plans: Vec<ComparisonPlan>,
}
#[derive(Debug)]
pub struct VerifiedConcepts {
    ownership: Arc<SourceOwnershipTable>,
    source_concepts: BTreeMap<SymbolKey, SourceConcept>,
    origins: Vec<FunctionOrigin>,
    plans: Vec<ComparisonPlan>,
    index: BTreeMap<(Type, ComparisonCapability), PlanId>,
    needs_source: Vec<bool>,
    safety: BTreeMap<Type, ConcreteSafety>,
}
impl VerifiedConcepts {
    /// Retain the admitted facts for a fresh verification transaction. A caller
    /// may change these inputs; the verifier checks them again with the code.
    pub fn verification_input(&self) -> ConceptInput {
        ConceptInput {
            ownership: Arc::clone(&self.ownership),
            source_concepts: self.source_concepts.values().cloned().collect(),
            function_origins: self.origins.clone(),
            comparison_plans: self.plans.clone(),
        }
    }
    pub fn ownership(&self) -> &SourceOwnershipTable {
        &self.ownership
    }
    pub fn source_concept(&self, key: &SymbolKey) -> Option<&SourceConcept> {
        self.source_concepts.get(key)
    }
    pub fn origin(&self, id: FunctionId) -> Option<&FunctionOrigin> {
        self.origins.get(id.0)
    }
    pub fn plans(&self) -> &[ComparisonPlan] {
        &self.plans
    }
    pub fn plan(&self, ty: Type, capability: ComparisonCapability) -> Option<PlanId> {
        self.index.get(&(ty, capability)).copied()
    }
    pub fn needs_source_comparison(&self, plan: PlanId) -> Option<bool> {
        self.needs_source.get(plan.0).copied()
    }
    pub fn safety(&self, ty: Type) -> Option<ConcreteSafety> {
        self.safety.get(&ty).copied()
    }
}
impl VerifiedProgram {
    pub fn concepts(&self) -> Option<&VerifiedConcepts> {
        self.concepts.as_ref()
    }
}
/// Admit the complete concept profile as one verification transaction.
pub fn verify_with_concepts(
    functions: Vec<Function>,
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    metadata: Vec<TypeMetadata>,
    sources: &[Arc<SourceSnapshot>],
    input: ConceptInput,
) -> Result<VerifiedProgram, VerificationError> {
    verify_with_concepts_and_rules(
        functions,
        records,
        variants,
        metadata,
        sources,
        input,
        Vec::new(),
    )
}

/// Rules participate in the same transaction as generated rule-check helpers.
pub fn verify_with_concepts_and_rules(
    functions: Vec<Function>,
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    metadata: Vec<TypeMetadata>,
    sources: &[Arc<SourceSnapshot>],
    input: ConceptInput,
    rules: Vec<crate::RuleMetadata>,
) -> Result<VerifiedProgram, VerificationError> {
    verify_with_concepts_and_rules_for(
        crate::LanguageProfile::V0_1,
        functions,
        records,
        variants,
        metadata,
        sources,
        input,
        rules,
    )
}

/// As `verify_with_concepts_and_rules`, under `profile`'s effect set.
#[allow(clippy::too_many_arguments)]
pub fn verify_with_concepts_and_rules_for(
    profile: crate::LanguageProfile,
    functions: Vec<Function>,
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    metadata: Vec<TypeMetadata>,
    sources: &[Arc<SourceSnapshot>],
    input: ConceptInput,
    rules: Vec<crate::RuleMetadata>,
) -> Result<VerifiedProgram, VerificationError> {
    if sources.is_empty() {
        return Err(err(V::LinkedVerificationRequiresSourceSnapshots));
    }
    let mut program =
        crate::verify_data_structure_sources_for(profile, functions, records, variants, sources)?;
    program.metadata = metadata;
    program.rules = rules;
    crate::metadata::verify_metadata(&program, program.metadata())?;
    let concepts = verify::verify(&program, input)?;
    program.concepts = Some(concepts);
    crate::collections::verify_operations(&program)?;
    crate::resource_flow::verify(&program)?;
    Ok(program)
}

#[cfg(test)]
mod tests;
