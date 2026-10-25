//! Typed control-flow core and structural verification for native generation.
#![forbid(unsafe_code)]
use crate::verification::Check as V;
mod diagnostics;
pub mod verification;
use rava_source::Span;
use std::collections::BTreeSet;
pub mod adapters;
mod allocation;
pub mod arguments;
pub mod binary;
pub mod bytes;
pub mod codec;
mod collections;
pub mod concepts;
pub mod console;
pub mod csv;
mod data;
pub mod database;
pub mod decisions;
pub mod entry;
pub mod environment;
pub mod example_evidence;
pub mod files;
pub mod httpclient;
pub mod httpserver;
pub mod io;
pub mod lists;
pub mod mathematics;
mod metadata;
pub mod patterns;
pub mod protocols;
pub mod random;
mod resource_flow;
pub mod resources;
pub mod security;
pub mod source_ownership;
pub mod standard;
pub mod statistics;
pub mod strings;
pub mod summaries;
pub mod texts;
pub mod time;
pub mod toml;
pub mod work;
pub use collections::CollectionOp;
pub use metadata::*;
mod variants;
pub use variants::*;
mod records;
pub use allocation::allocation_depths;
pub use records::*;

pub const MAX_FUNCTIONS: usize = 1024;
pub const MAX_PARAMETERS: usize = 256;
pub const MAX_BLOCKS: usize = 256;
pub const MAX_REGISTERS: usize = 65_536;
pub const MAX_SEMANTIC_FACTS: usize = 262_144;
/// Effect names by bit. Language 0.1 uses the first eight; 0.2 adds
/// Environment and Secret at the end, so 0.1 encodings never change.
pub const EFFECT_NAMES: [&str; 10] = [
    "FileRead",
    "FileWrite",
    "Network",
    "Clock",
    "Random",
    "Console",
    "State",
    "Task",
    "Environment",
    "Secret",
];
/// Every effect bit some language profile admits; structural checks of
/// function types accept these, and each profile checks its own names.
pub const KNOWN_EFFECT_BITS: u16 = (1 << EFFECT_NAMES.len()) - 1;
/// The language profile a program is checked and verified under (Design 112).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LanguageProfile {
    #[default]
    V0_1,
    V0_2,
    /// The language under development: 0.0.2 plus optional grant entry parameters.
    V0_3,
}
impl LanguageProfile {
    /// The language under development: what `rava init` writes and what a source without a
    /// manifest is checked as. Rava is unreleased, so only this version is maintained.
    pub const CURRENT: Self = Self::V0_3;
    /// The language's semantic version, as a manifest selects it:
    /// `language = "0.0.2"`.
    pub fn language(self) -> &'static str {
        match self {
            Self::V0_1 => "0.0.1",
            Self::V0_2 => "0.0.2",
            Self::V0_3 => "0.0.3",
        }
    }
    /// The language a manifest's `language` names. `0.1` is the earlier
    /// spelling of 0.0.1, which existing manifests keep until they move.
    pub fn from_language(text: &str) -> Option<Self> {
        match text {
            "0.0.1" | "0.1" => Some(Self::V0_1),
            "0.0.2" => Some(Self::V0_2),
            "0.0.3" => Some(Self::V0_3),
            _ => None,
        }
    }
    /// The profile identity standard modules list, `rava-0.0.1`.
    pub fn name(self) -> &'static str {
        match self {
            Self::V0_1 => "rava-0.0.1",
            Self::V0_2 => "rava-0.0.2",
            Self::V0_3 => "rava-0.0.3",
        }
    }
    /// The effect names this profile admits, in bit order.
    pub fn effect_names(self) -> &'static [&'static str] {
        match self {
            Self::V0_1 => &EFFECT_NAMES[..8],
            Self::V0_2 | Self::V0_3 => &EFFECT_NAMES[..],
        }
    }
    /// The effect bits this profile admits.
    pub fn effect_mask(self) -> u16 {
        (1u16 << self.effect_names().len()) - 1
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Type {
    Variant(VariantId),
    Record(RecordId),
    String,
    Int,
    Number,
    Bool,
    Unit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Register(pub usize);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockId(pub usize);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FunctionId(pub usize);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    Equal,
    Unequal,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisterInfo {
    pub ty: Type,
    pub span: Span,
    pub name: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub label: String,
    pub register: Register,
    pub ty: Type,
    pub span: Span,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    /// A call into an admitted native adapter (Design 61 section 3): indexes
    /// into the program's verified adapter table, never a symbol or address.
    Adapter {
        adapter: u32,
        operation: u32,
        arguments: Vec<Register>,
        /// Each scoped callback argument with the closure dispatch function
        /// that runs it (Design 61 section 5).
        callbacks: Vec<adapters::AdapterCallback>,
    },
    Tasks {
        function: FunctionId,
        arguments: Vec<Register>,
        until_imperfect: bool,
    },
    /// `Rava.Work`'s `run workers` (Design 112, WP06 increment 4): the
    /// function is the dispatcher that runs a plan's work closure with that
    /// worker's Ports.
    Workers {
        function: FunctionId,
        arguments: Vec<Register>,
    },
    HttpServe {
        function: FunctionId,
        arguments: Vec<Register>,
    },
    Collection {
        operation: CollectionOp,
        arguments: Vec<Register>,
    },
    ConstructVariant {
        variant: VariantId,
        case: usize,
        payload: Option<Register>,
    },
    IsCase {
        value: Register,
        variant: VariantId,
        case: usize,
    },
    VariantPayload {
        value: Register,
        variant: VariantId,
        case: usize,
    },
    ConstructRecord {
        record: RecordId,
        fields: Vec<Register>,
    },
    ProjectField {
        value: Register,
        record: RecordId,
        field: usize,
    },
    BeginScope,
    RenewScope(Register),
    EndScope(Register),
    BeginSemanticWork,
    SemanticWorkTick,
    EndSemanticWork,
    String(String),
    Concatenate(Register, Register),
    Integer {
        radix: u32,
        digits: String,
    },
    Number {
        numerator: String,
        denominator: String,
    },
    AsNumber(Register),
    Bool(bool),
    Unit,
    Negate(Register),
    Not(Register),
    Add(Register, Register),
    Subtract(Register, Register),
    Multiply(Register, Register),
    Divide(Register, Register),
    Compare(Comparison, Register, Register),
    Call {
        function: FunctionId,
        arguments: Vec<Register>,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instruction {
    pub destination: Register,
    pub operation: Operation,
    pub span: Span,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Terminator {
    Trap,
    Return(Register),
    Jump {
        target: BlockId,
        arguments: Vec<Register>,
    },
    Branch {
        condition: Register,
        yes: BlockId,
        no: BlockId,
    },
    TailCall {
        function: FunctionId,
        arguments: Vec<Register>,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub parameters: Vec<Register>,
    pub instructions: Vec<Instruction>,
    pub terminator: Terminator,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub span: Span,
    pub parameters: Vec<Parameter>,
    pub result_type: Type,
    pub effects: u16,
    pub registers: Vec<RegisterInfo>,
    pub blocks: Vec<Block>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SemanticFactKind {
    Declaration,
    Reference,
    Call,
    Projection,
    QueryStage,
    Vocabulary,
    Exit,
}

impl SemanticFactKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Declaration => "declaration",
            Self::Reference => "reference",
            Self::Call => "call",
            Self::Projection => "projection",
            Self::QueryStage => "query_stage",
            Self::Vocabulary => "vocabulary",
            Self::Exit => "exit",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SemanticArgument {
    pub label: String,
    pub parameter: String,
    pub ty: String,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuerySchedule {
    Sequential,
}

impl QuerySchedule {
    pub fn name(self) -> &'static str {
        match self {
            Self::Sequential => "sequential",
        }
    }

    pub fn reason(self, parallel_requested: bool) -> &'static str {
        match (self, parallel_requested) {
            (Self::Sequential, false) => "reference-stage-order",
            (Self::Sequential, true) => "termination-preserving-parallel-schedule-not-established",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SemanticFactDetails {
    Declaration {
        role: String,
    },
    Reference {
        role: String,
    },
    Call {
        arguments: Vec<SemanticArgument>,
        type_arguments: Vec<(String, String)>,
    },
    Projection {
        owner_type: String,
        field: String,
    },
    QueryStage {
        row_binding: String,
        row_type: String,
        input_type: String,
        output_type: String,
        parallel_requested: bool,
        execution_schedule: QuerySchedule,
    },
    Vocabulary {
        selector: Option<String>,
        counting_policy: Option<String>,
        threshold: Option<String>,
        fingerprint: Option<String>,
        dependencies: Vec<String>,
    },
    Exit {
        target_kind: String,
        target: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SemanticFact {
    pub kind: SemanticFactKind,
    pub span: Span,
    pub definition: Option<Span>,
    pub identity: String,
    pub display_type: Option<String>,
    pub effects: Vec<String>,
    pub details: SemanticFactDetails,
}

#[derive(Debug)]
pub struct VerifiedProgram {
    profile: LanguageProfile,
    example_evidence: Option<example_evidence::CheckedExampleEvidence>,
    concepts: Option<concepts::VerifiedConcepts>,
    sources: Vec<std::sync::Arc<rava_source::SourceSnapshot>>,
    /// The files of the bundled library's modules; every other source is the program's own.
    bundled_files: Vec<rava_source::FileId>,
    metadata: Vec<TypeMetadata>,
    rules: Vec<RuleMetadata>,
    explanations: Vec<NarrativeExplanation>,
    semantic_facts: Vec<SemanticFact>,
    variants: Vec<VariantType>,
    records: Vec<RecordType>,
    functions: Vec<Function>,
    adapters: Option<adapters::AdapterTable>,
}
#[derive(Clone, Debug)]
pub struct NarrativeExplanation {
    pub operation: String,
    pub span: Span,
    pub name: String,
    pub input_type: String,
    pub output_type: String,
    pub selector: Option<String>,
    pub counting_policy: Option<String>,
    pub threshold: Option<String>,
    pub fingerprint: Option<String>,
    pub dependencies: Vec<String>,
}
impl VerifiedProgram {
    /// The language profile this program was verified under.
    pub fn profile(&self) -> LanguageProfile {
        self.profile
    }
    /// Whether the program uses the I/O test registration's operations, which
    /// only compilations that enable them can contain (Design 112, increment
    /// 5). A launch installs the registration for such a program.
    pub fn test_registration(&self) -> bool {
        self.functions.iter().any(|function| {
            function.blocks.iter().any(|block| {
                block.instructions.iter().any(|instruction| {
                    matches!(&instruction.operation, Operation::Collection { operation, .. }
                        if crate::io::TEST_OPERATIONS
                            .iter()
                            .any(|test| test.code == *operation as u32))
                })
            })
        })
    }
    pub fn source(&self, span: Span) -> Option<&rava_source::SourceSnapshot> {
        self.sources
            .iter()
            .find(|s| s.file() == span.file() && s.revision() == span.revision())
            .map(|s| s.as_ref())
    }

    pub fn sources(&self) -> &[std::sync::Arc<rava_source::SourceSnapshot>] {
        &self.sources
    }

    pub fn explanations(&self) -> &[NarrativeExplanation] {
        &self.explanations
    }

    pub fn semantic_facts(&self) -> &[SemanticFact] {
        &self.semantic_facts
    }

    /// Retained element storage, including spare slots, for shared metadata ledgers.
    pub fn semantic_facts_capacity(&self) -> usize {
        self.semantic_facts.capacity()
    }

    /// Mark the files that hold the bundled library's modules. A failure records the nearest
    /// line outside them as where its call came from.
    pub fn with_bundled_files(
        mut self,
        files: impl IntoIterator<Item = rava_source::FileId>,
    ) -> Self {
        self.bundled_files = files.into_iter().collect();
        self.bundled_files
            .sort_unstable_by_key(|file| file.number());
        self.bundled_files.dedup();
        self
    }
    /// Whether `span` lies in a bundled module rather than in the program's own source.
    pub fn is_bundled(&self, span: Span) -> bool {
        self.bundled_files
            .binary_search_by_key(&span.file().number(), |file| file.number())
            .is_ok()
    }
    pub fn with_semantic_facts(
        mut self,
        values: Vec<SemanticFact>,
    ) -> Result<Self, VerificationError> {
        if values.len() > MAX_SEMANTIC_FACTS {
            return Err(err(V::SemanticFactCountExceeded).budget(
                "semantic facts",
                MAX_SEMANTIC_FACTS,
                values.len(),
            ));
        }
        let mut size = 0usize;
        for value in &values {
            if !self.sources.is_empty() {
                self.source(value.span)
                    .ok_or_else(|| err(V::SemanticFactOriginAbsentFromSourceMap))?
                    .slice(value.span)
                    .map_err(|e| err(V::SourceLocation).detail(e.to_string()))?;
                if let Some(definition) = value.definition {
                    self.source(definition)
                        .ok_or_else(|| err(V::SemanticFactDefinitionAbsentFromSourceMap))?
                        .slice(definition)
                        .map_err(|e| err(V::SourceLocation).detail(e.to_string()))?;
                }
            }
            let mut text = vec![&value.identity];
            text.extend(value.display_type.iter());
            text.extend(value.effects.iter());
            match &value.details {
                SemanticFactDetails::Declaration { role }
                | SemanticFactDetails::Reference { role } => text.push(role),
                SemanticFactDetails::Call {
                    arguments,
                    type_arguments,
                } => {
                    for (name, ty) in type_arguments {
                        text.extend([name, ty]);
                    }
                    for argument in arguments {
                        if !self.sources.is_empty() {
                            self.source(argument.span)
                                .ok_or_else(|| err(V::SemanticArgumentOriginAbsentFromSourceMap))?
                                .slice(argument.span)
                                .map_err(|e| err(V::SourceLocation).detail(e.to_string()))?;
                        }
                        text.extend([&argument.label, &argument.parameter, &argument.ty]);
                    }
                }
                SemanticFactDetails::Projection { owner_type, field } => {
                    text.extend([owner_type, field]);
                }
                SemanticFactDetails::QueryStage {
                    row_binding,
                    row_type,
                    input_type,
                    output_type,
                    ..
                } => text.extend([row_binding, row_type, input_type, output_type]),
                SemanticFactDetails::Vocabulary {
                    selector,
                    counting_policy,
                    threshold,
                    fingerprint,
                    dependencies,
                } => {
                    text.extend(selector.iter());
                    text.extend(counting_policy.iter());
                    text.extend(threshold.iter());
                    text.extend(fingerprint.iter());
                    text.extend(dependencies.iter());
                }
                SemanticFactDetails::Exit {
                    target_kind,
                    target,
                } => text.extend([target_kind, target]),
            }
            for item in text {
                size = size.saturating_add(item.len());
                if item.chars().any(char::is_control) || size > 16 * 1024 * 1024 {
                    return Err(err(V::SemanticFactTextBudgetOrContentIsInvalid));
                }
            }
        }
        self.semantic_facts = values;
        Ok(self)
    }
    pub fn with_explanations(
        mut self,
        values: Vec<NarrativeExplanation>,
    ) -> Result<Self, VerificationError> {
        if values.len() > 65536 {
            return Err(err(V::NarrativeExplanationCountExceeded).budget(
                "narrative explanations",
                65536,
                values.len(),
            ));
        }
        let mut size = 0usize;
        for value in &values {
            if !self.sources.is_empty() {
                self.source(value.span)
                    .ok_or_else(|| err(V::ExplanationOriginAbsentFromSourceMap))?
                    .slice(value.span)
                    .map_err(|e| err(V::SourceLocation).detail(e.to_string()))?;
            }
            for text in [
                &value.operation,
                &value.name,
                &value.input_type,
                &value.output_type,
            ]
            .into_iter()
            .chain(value.selector.iter())
            .chain(value.counting_policy.iter())
            .chain(value.threshold.iter())
            .chain(value.fingerprint.iter())
            .chain(value.dependencies.iter())
            {
                size = size.saturating_add(text.len());
                if text.chars().any(char::is_control) || size > 16 * 1024 * 1024 {
                    return Err(err(V::NarrativeExplanationTextBudgetOrContentIsInvalid));
                }
            }
        }
        self.explanations = values;
        Ok(self)
    }
    pub fn metadata(&self) -> &[TypeMetadata] {
        &self.metadata
    }
    pub fn rules(&self) -> &[RuleMetadata] {
        &self.rules
    }
    pub fn variants(&self) -> &[VariantType] {
        &self.variants
    }
    pub fn records(&self) -> &[RecordType] {
        &self.records
    }
    pub fn type_name(&self, ty: Type) -> &str {
        self.metadata.iter().find(|m| m.ty == ty).map_or_else(
            || data_type_name(ty, &self.records, &self.variants),
            |m| m.display_name.as_str(),
        )
    }
    /// The verified adapter table, when the program calls native adapters.
    pub fn adapters(&self) -> Option<&adapters::AdapterTable> {
        self.adapters.as_ref()
    }
    pub fn functions(&self) -> &[Function] {
        &self.functions
    }
    pub fn entry(&self) -> Option<FunctionId> {
        self.functions
            .iter()
            .position(|f| f.name == "main")
            .map(FunctionId)
    }
    pub fn maximum_arity(&self) -> usize {
        self.functions
            .iter()
            .map(|f| f.parameters.len())
            .max()
            .unwrap_or(0)
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationError(pub String, pub Box<verification::Evidence>);
impl std::fmt::Display for VerificationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for VerificationError {}
fn err(check: V) -> VerificationError {
    VerificationError::new(check)
}

pub fn verify(functions: Vec<Function>) -> Result<VerifiedProgram, VerificationError> {
    verify_with_records(functions, Vec::new())
}
pub fn verify_with_records(
    functions: Vec<Function>,
    records: Vec<RecordType>,
) -> Result<VerifiedProgram, VerificationError> {
    verify_with_data(functions, records, Vec::new())
}
pub fn verify_with_data(
    functions: Vec<Function>,
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
) -> Result<VerifiedProgram, VerificationError> {
    verify_with_metadata(functions, records, variants, Vec::new())
}
fn verify_data_structure(
    functions: Vec<Function>,
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
) -> Result<VerifiedProgram, VerificationError> {
    verify_data_structure_sources(functions, records, variants, &[])
}
fn verify_data_structure_sources(
    functions: Vec<Function>,
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    sources: &[std::sync::Arc<rava_source::SourceSnapshot>],
) -> Result<VerifiedProgram, VerificationError> {
    verify_data_structure_sources_for(LanguageProfile::V0_1, functions, records, variants, sources)
}
fn verify_data_structure_sources_for(
    profile: LanguageProfile,
    functions: Vec<Function>,
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    sources: &[std::sync::Arc<rava_source::SourceSnapshot>],
) -> Result<VerifiedProgram, VerificationError> {
    if !sources.is_empty() {
        let validate = |span: Span| -> Result<(), VerificationError> {
            sources
                .iter()
                .find(|s| s.file() == span.file() && s.revision() == span.revision())
                .ok_or_else(|| err(V::OriginIsAbsentFromCompilationSourceMap).at(span))?
                .slice(span)
                .map_err(|e| err(V::SourceLocation).detail(e.to_string()))?;
            Ok(())
        };
        for f in &functions {
            validate(f.span)?;
            for p in &f.parameters {
                validate(p.span)?;
            }
            for r in &f.registers {
                validate(r.span)?;
            }
            for b in &f.blocks {
                for i in &b.instructions {
                    validate(i.span)?;
                }
            }
        }
        for r in &records {
            validate(r.span)?;
            for f in &r.fields {
                validate(f.span)?;
            }
        }
        for v in &variants {
            validate(v.span)?;
            for c in &v.cases {
                validate(c.span)?;
            }
        }
    }
    verify_data_types_with_sources(&records, &variants, sources)?;
    if functions.len() > MAX_FUNCTIONS {
        return Err(err(V::FunctionBudgetExceeded).budget(
            "compiled functions",
            MAX_FUNCTIONS,
            functions.len(),
        ));
    }
    let mut names = BTreeSet::new();
    for function in &functions {
        if !names.insert(&function.name) {
            return Err(err(V::DuplicateFunctionName));
        }
        verify_function(
            function,
            &functions,
            &records,
            &variants,
            !sources.is_empty(),
            profile.effect_mask(),
        )
        .map_err(|e| e.in_function(&function.name).at(function.span))?;
        allocation::verify_lifetimes(function)
            .map_err(|e| e.in_function(&function.name).at(function.span))?;
        variants::verify_payload_access(function, &variants)
            .map_err(|e| e.in_function(&function.name).at(function.span))?;
    }
    Ok(VerifiedProgram {
        profile,
        example_evidence: None,
        concepts: None,
        sources: sources.to_vec(),
        bundled_files: Vec::new(),
        metadata: Vec::new(),
        rules: Vec::new(),
        explanations: Vec::new(),
        semantic_facts: Vec::new(),
        functions,
        records,
        variants,
        adapters: None,
    })
}
/// Validate all data-layout origins before permitting linked source revisions.
pub fn verify_data_types_with_sources(
    records: &[RecordType],
    variants: &[VariantType],
    sources: &[std::sync::Arc<rava_source::SourceSnapshot>],
) -> Result<(), VerificationError> {
    if !sources.is_empty() {
        let validate = |span: Span| -> Result<(), VerificationError> {
            sources
                .iter()
                .find(|s| s.file() == span.file() && s.revision() == span.revision())
                .ok_or_else(|| err(V::DataOriginIsAbsentFromSourceMap).at(span))?
                .slice(span)
                .map_err(|e| err(V::SourceLocation).detail(e.to_string()))?;
            Ok(())
        };
        for r in records {
            validate(r.span)?;
            for f in &r.fields {
                validate(f.span)?;
            }
        }
        for v in variants {
            validate(v.span)?;
            for c in &v.cases {
                validate(c.span)?;
            }
        }
    }
    records::verify_record_structure(records, variants, !sources.is_empty())?;
    variants::verify_variant_structure(records, variants, !sources.is_empty())
}
fn verify_function(
    f: &Function,
    functions: &[Function],
    records: &[RecordType],
    variants: &[VariantType],
    validated_sources: bool,
    effect_mask: u16,
) -> Result<(), VerificationError> {
    if !valid_data_type(f.result_type, records, variants)
        || f.registers
            .iter()
            .any(|r| !valid_data_type(r.ty, records, variants))
        || f.parameters
            .iter()
            .any(|p| !valid_data_type(p.ty, records, variants))
    {
        return Err(err(V::UnknownNominalTypeInFunction));
    }
    if f.parameters.len() > MAX_PARAMETERS
        || f.blocks.is_empty()
        || f.blocks.len() > MAX_BLOCKS
        || f.registers.len() > MAX_REGISTERS
    {
        return Err(err(V::InvalidCoreDimensions));
    }
    if f.effects & !effect_mask != 0 {
        return Err(err(V::UnknownEffectBit));
    }
    if !f.blocks[0].parameters.is_empty() {
        return Err(err(V::EntryBlockReceivesFunctionParametersDirectly));
    }
    for info in &f.registers {
        if !validated_sources
            && (info.span.file() != f.span.file() || info.span.revision() != f.span.revision())
        {
            return Err(err(V::RegisterBelongsToAnotherSourceRevision));
        }
    }
    let ty = |r: Register| {
        f.registers
            .get(r.0)
            .map(|i| i.ty)
            .ok_or_else(|| err(V::InvalidRegisterIdentity))
    };
    let mut definitions = vec![None; f.registers.len()];
    let mut define =
        |r: Register, block: usize, position: usize| -> Result<(), VerificationError> {
            let Some(slot) = definitions.get_mut(r.0) else {
                return Err(err(V::DefinitionHasInvalidRegisterIdentity));
            };
            if slot.replace((block, position)).is_some() {
                return Err(err(V::RegisterDefinedMoreThanOnce));
            }
            Ok(())
        };
    let mut labels = BTreeSet::new();
    for p in &f.parameters {
        if !labels.insert(&p.label) {
            return Err(err(V::DuplicateParameterLabel));
        }
        if ty(p.register)? != p.ty {
            return Err(err(V::ParameterTypeMismatch));
        }
        define(p.register, 0, 0)?;
    }
    for (block, b) in f.blocks.iter().enumerate() {
        for r in &b.parameters {
            define(*r, block, 0)?;
        }
        for (position, i) in b.instructions.iter().enumerate() {
            define(i.destination, block, position + 1)?;
        }
    }
    if definitions.iter().any(Option::is_none) {
        return Err(err(V::RegisterLacksADefinition));
    }
    let n = f.blocks.len();
    let mut predecessors = vec![Vec::new(); n];
    for (from, b) in f.blocks.iter().enumerate() {
        let targets = match &b.terminator {
            Terminator::Jump { target, .. } => vec![target.0],
            Terminator::Branch { yes, no, .. } => vec![yes.0, no.0],
            _ => vec![],
        };
        for to in targets {
            if to >= n {
                return Err(err(V::InvalidBlockDestination));
            }
            if to == 0 {
                return Err(err(V::EntryBlockCannotBeABranchTarget));
            }
            if !predecessors[to].contains(&from) {
                predecessors[to].push(from);
            }
        }
    }
    let mut reachable = vec![false; n];
    let mut pending = vec![0];
    while let Some(b) = pending.pop() {
        if reachable[b] {
            continue;
        }
        reachable[b] = true;
        match f.blocks[b].terminator {
            Terminator::Jump { target, .. } => pending.push(target.0),
            Terminator::Branch { yes, no, .. } => {
                pending.push(yes.0);
                pending.push(no.0);
            }
            _ => {}
        }
    }
    if reachable.iter().any(|r| !*r) {
        return Err(err(V::UnreachableCoreBlock));
    }
    let mut dominators = vec![vec![true; n]; n];
    dominators[0].fill(false);
    dominators[0][0] = true;
    loop {
        let mut changed = false;
        for b in 1..n {
            let mut row = vec![true; n];
            for predecessor in &predecessors[b] {
                for (i, cell) in row.iter_mut().enumerate() {
                    *cell &= dominators[*predecessor][i];
                }
            }
            row[b] = true;
            if row != dominators[b] {
                dominators[b] = row;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for (block, b) in f.blocks.iter().enumerate() {
        let available = |r: Register, position: usize| -> Result<Type, VerificationError> {
            let Some(Some((defined_block, defined_position))) = definitions.get(r.0) else {
                return Err(err(V::UndefinedOperand));
            };
            if (*defined_block == block && *defined_position >= position)
                || !dominators[block][*defined_block]
            {
                return Err(err(V::OperandDefinitionDoesNotDominateItsUse));
            }
            ty(r)
        };
        let call_type = |target: FunctionId,
                         args: &[Register],
                         position: usize|
         -> Result<Type, VerificationError> {
            let callee = functions
                .get(target.0)
                .ok_or_else(|| err(V::InvalidFunctionIdentity))?;
            if callee.effects & !f.effects != 0 {
                return Err(err(V::CalleeEffectsExceedCallerDeclaration));
            }
            if args.len() != callee.parameters.len() {
                return Err(err(V::CallArityMismatch));
            }
            for (r, p) in args.iter().zip(&callee.parameters) {
                if available(*r, position)? != p.ty {
                    return Err(err(V::CallArgumentTypeMismatch).types(
                        data_type_name(p.ty, records, variants),
                        data_type_name(available(*r, position)?, records, variants),
                    ));
                }
            }
            Ok(callee.result_type)
        };
        for (idx, instruction) in b.instructions.iter().enumerate() {
            let checked = (|| {
                let position = idx + 1;
                let expected = match &instruction.operation {
                    Operation::ConstructVariant {
                        variant,
                        case,
                        payload,
                    } => {
                        let case = variants
                            .get(variant.0)
                            .and_then(|v| v.cases.get(*case))
                            .ok_or_else(|| err(V::UnknownVariantConstructionCase))?;
                        let actual = payload.map(|r| available(r, position)).transpose()?;
                        if actual != case.payload {
                            return Err(err(V::VariantPayloadArityOrTypeMismatch));
                        }
                        Type::Variant(*variant)
                    }
                    Operation::IsCase {
                        value,
                        variant,
                        case,
                    }
                    | Operation::VariantPayload {
                        value,
                        variant,
                        case,
                    } => {
                        if available(*value, position)? != Type::Variant(*variant) {
                            return Err(err(V::VariantOperationNominalTypeMismatch));
                        }
                        let case = variants
                            .get(variant.0)
                            .and_then(|v| v.cases.get(*case))
                            .ok_or_else(|| err(V::UnknownVariantCase))?;
                        if matches!(instruction.operation, Operation::IsCase { .. }) {
                            Type::Bool
                        } else {
                            case.payload
                                .ok_or_else(|| err(V::NullaryVariantHasNoPayload))?
                        }
                    }
                    Operation::ConstructRecord { record, fields } => {
                        let layout = records
                            .get(record.0)
                            .ok_or_else(|| err(V::UnknownRecordConstructionLayout))?;
                        if fields.len() != layout.fields.len() {
                            return Err(err(V::RecordFieldArityMismatch));
                        }
                        for (value, field) in fields.iter().zip(&layout.fields) {
                            if available(*value, position)? != field.ty {
                                return Err(err(V::RecordFieldTypeMismatch));
                            }
                        }
                        Type::Record(*record)
                    }
                    Operation::ProjectField {
                        value,
                        record,
                        field,
                    } => {
                        if available(*value, position)? != Type::Record(*record) {
                            return Err(err(V::RecordProjectionTypeMismatch));
                        }
                        records
                            .get(record.0)
                            .and_then(|r| r.fields.get(*field))
                            .map(|f| f.ty)
                            .ok_or_else(|| err(V::UnknownRecordFieldIndex))?
                    }
                    Operation::BeginScope
                    | Operation::BeginSemanticWork
                    | Operation::SemanticWorkTick
                    | Operation::EndSemanticWork => Type::Unit,
                    Operation::RenewScope(value) | Operation::EndScope(value) => {
                        available(*value, position)?
                    }
                    Operation::Integer { radix, digits } => {
                        if ![10, 16].contains(radix)
                            || digits.is_empty()
                            || digits.len() > 4096
                            || !digits.chars().all(|c| c.is_ascii() && c.is_digit(*radix))
                        {
                            return Err(err(V::InvalidIntegerConstant));
                        }
                        Type::Int
                    }
                    Operation::String(value) => {
                        if value.len() > 1_048_576 {
                            return Err(err(V::StringConstantExceedsValueBudget));
                        }
                        Type::String
                    }
                    Operation::Concatenate(a, b) => {
                        if available(*a, position)? != Type::String
                            || available(*b, position)? != Type::String
                        {
                            return Err(err(V::ConcatenateRequiresStringOperands));
                        }
                        Type::String
                    }
                    Operation::Number {
                        numerator,
                        denominator,
                    } => {
                        if [numerator, denominator].iter().any(|s| {
                            s.is_empty() || s.len() > 8193 || !s.bytes().all(|b| b.is_ascii_digit())
                        }) || denominator.bytes().all(|b| b == b'0')
                        {
                            return Err(err(V::InvalidExactNumberConstant));
                        }
                        Type::Number
                    }
                    Operation::AsNumber(r) => {
                        if available(*r, position)? != Type::Int {
                            return Err(err(V::AsNumberRequiresInt));
                        }
                        Type::Number
                    }
                    Operation::Bool(_) => Type::Bool,
                    Operation::Unit => Type::Unit,
                    Operation::Negate(r) => {
                        let ty = available(*r, position)?;
                        if !matches!(ty, Type::Int | Type::Number) {
                            return Err(err(V::NegationNeedsANumericOperand));
                        }
                        ty
                    }
                    Operation::Not(r) => {
                        if available(*r, position)? != Type::Bool {
                            return Err(err(V::LogicalNotNeedsBool));
                        }
                        Type::Bool
                    }
                    Operation::Add(a, b)
                    | Operation::Subtract(a, b)
                    | Operation::Multiply(a, b) => {
                        let left = available(*a, position)?;
                        let right = available(*b, position)?;
                        if left != right || !matches!(left, Type::Int | Type::Number) {
                            return Err(err(V::ArithmeticNeedsMatchingNumericOperands));
                        }
                        left
                    }
                    Operation::Collection {
                        operation,
                        arguments,
                    } => {
                        if arguments.len() != operation.arity() {
                            return Err(err(V::CollectionArgumentCountMismatch));
                        }
                        for argument in arguments {
                            available(*argument, position)?;
                        }
                        ty(instruction.destination)?
                    }
                    // Signatures are checked against the adapter table by
                    // `VerifiedProgram::with_adapters`; engines refuse an
                    // adapter call in a program without a verified table.
                    Operation::Adapter {
                        arguments,
                        callbacks,
                        ..
                    } => {
                        for argument in arguments {
                            available(*argument, position)?;
                        }
                        let mut seen = BTreeSet::new();
                        for callback in callbacks {
                            let argument = arguments
                                .get(callback.argument as usize)
                                .ok_or_else(|| err(V::AdapterArgumentMismatch))?;
                            let dispatch = functions
                                .get(callback.function.0)
                                .ok_or_else(|| err(V::AdapterArgumentMismatch))?;
                            if !seen.insert(callback.argument)
                                || dispatch.parameters.first().map(|p| p.ty) != Some(ty(*argument)?)
                            {
                                return Err(err(V::AdapterArgumentMismatch));
                            }
                        }
                        ty(instruction.destination)?
                    }
                    Operation::Divide(a, b) => {
                        let left = available(*a, position)?;
                        if !matches!(left, Type::Int | Type::Number)
                            || available(*b, position)? != left
                        {
                            return Err(err(V::DivisionNeedsMatchingExactNumericOperands));
                        }
                        Type::Number
                    }
                    Operation::Compare(comparison, a, b) => {
                        let a = available(*a, position)?;
                        let b = available(*b, position)?;
                        if a != b {
                            return Err(err(V::ComparisonOperandMismatch));
                        }
                        if !matches!(comparison, Comparison::Equal | Comparison::Unequal)
                            && !supports_order(a, variants)
                        {
                            return Err(err(V::OrderedComparisonNeedsIntNumberOrString));
                        }
                        Type::Bool
                    }
                    Operation::Tasks {
                        function,
                        arguments,
                        ..
                    } => {
                        if arguments.len() != 3 || function.0 >= functions.len() {
                            return Err(err(V::InvalidTaskOperationDimensions));
                        }
                        for argument in arguments {
                            available(*argument, position)?;
                        }
                        // The caller holds the eight 0.1 effects its callbacks
                        // may use; a 0.2 caller may hold more (Design 112).
                        if f.effects & 0xff != 0xff {
                            return Err(err(V::TaskOperationRequiresAllCallbackEffects));
                        }
                        ty(instruction.destination)?
                    }
                    Operation::HttpServe {
                        function,
                        arguments,
                    } => {
                        if arguments.len() != 3 || function.0 >= functions.len() {
                            return Err(err(V::InvalidTaskOperationDimensions));
                        }
                        for argument in arguments {
                            available(*argument, position)?;
                        }
                        if (functions[function.0].effects | 4) & !f.effects != 0 {
                            return Err(err(V::ResourceOperationExceedsFunctionEffects));
                        }
                        ty(instruction.destination)?
                    }
                    Operation::Workers {
                        function,
                        arguments,
                    } => {
                        if arguments.len() != work::RUN_WORKERS.parameters.len()
                            || function.0 >= functions.len()
                        {
                            return Err(err(V::InvalidTaskOperationDimensions));
                        }
                        for argument in arguments {
                            available(*argument, position)?;
                        }
                        // Work callbacks may use every 0.2 effect, so the
                        // caller holds all of them.
                        if f.effects & work::WORK_EFFECTS != work::WORK_EFFECTS {
                            return Err(err(V::TaskOperationRequiresAllCallbackEffects));
                        }
                        ty(instruction.destination)?
                    }
                    Operation::Call {
                        function,
                        arguments,
                    } => call_type(*function, arguments, position)?,
                };
                if ty(instruction.destination)? != expected {
                    return Err(err(V::InstructionResultTypeMismatch).types(
                        data_type_name(expected, records, variants),
                        data_type_name(ty(instruction.destination)?, records, variants),
                    ));
                }
                Ok(())
            })();
            checked.map_err(|e: VerificationError| {
                e.at(instruction.span)
                    .subject(instruction.operation.diagnostic_name())
            })?;
        }
        let position = b.instructions.len() + 1;
        match &b.terminator {
            Terminator::Trap => {}
            Terminator::Return(r) => {
                if available(*r, position)? != f.result_type {
                    return Err(err(V::ReturnTypeMismatch).at(f.registers[r.0].span).types(
                        data_type_name(f.result_type, records, variants),
                        data_type_name(available(*r, position)?, records, variants),
                    ));
                }
            }
            Terminator::Jump { target, arguments } => {
                let params = &f.blocks[target.0].parameters;
                if arguments.len() != params.len() {
                    return Err(err(V::BlockArgumentArityMismatch));
                }
                for (r, p) in arguments.iter().zip(params) {
                    if available(*r, position)? != ty(*p)? {
                        return Err(err(V::BlockArgumentTypeMismatch));
                    }
                }
            }
            Terminator::Branch { condition, yes, no } => {
                if available(*condition, position)? != Type::Bool {
                    return Err(err(V::BranchConditionNeedsBool)
                        .at(f.registers[condition.0].span)
                        .types(
                            "Bool",
                            data_type_name(available(*condition, position)?, records, variants),
                        ));
                }
                if !f.blocks[yes.0].parameters.is_empty() || !f.blocks[no.0].parameters.is_empty() {
                    return Err(err(V::ConditionalBranchTargetsReceiveNoParameters));
                }
            }
            Terminator::TailCall {
                function,
                arguments,
            } => {
                if call_type(*function, arguments, position)? != f.result_type {
                    return Err(err(V::TailReturnTypeMismatch));
                }
            }
        }
    }
    Ok(())
}

/// Prelude operations implemented by the current native value profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primitive {
    AsNumber,
    Concatenate,
}
#[derive(Debug)]
pub struct PrimitiveDescriptor {
    pub primitive: Primitive,
    pub name: &'static str,
    pub parameters: &'static [(&'static str, Type)],
    pub result: Type,
    pub effects: u16,
    pub rule: &'static str,
}
pub const PRIMITIVES: &[PrimitiveDescriptor] = &[
    PrimitiveDescriptor {
        primitive: Primitive::AsNumber,
        name: "as number",
        parameters: &[("value", Type::Int)],
        result: Type::Number,
        effects: 0,
        rule: "R009",
    },
    PrimitiveDescriptor {
        primitive: Primitive::Concatenate,
        name: "concatenate",
        parameters: &[("left", Type::String), ("right", Type::String)],
        result: Type::String,
        effects: 0,
        rule: "R012",
    },
];
pub fn primitive(name: &str) -> Option<&'static PrimitiveDescriptor> {
    PRIMITIVES.iter().find(|p| p.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    fn span() -> Span {
        SourceStore::default()
            .add("core", b"", SourceLimit::default())
            .unwrap()
            .span(0..0)
            .unwrap()
    }
    fn simple() -> Function {
        let s = span();
        Function {
            name: "main".into(),
            span: s,
            parameters: vec![],
            result_type: Type::Int,
            effects: 0,
            registers: vec![RegisterInfo {
                ty: Type::Int,
                span: s,
                name: None,
            }],
            blocks: vec![Block {
                parameters: vec![],
                instructions: vec![Instruction {
                    destination: Register(0),
                    operation: Operation::Integer {
                        radix: 10,
                        digits: "42".into(),
                    },
                    span: s,
                }],
                terminator: Terminator::Return(Register(0)),
            }],
        }
    }
    #[test]
    fn valid_core_and_empty_library() {
        assert!(verify(vec![simple()]).is_ok());
        assert!(verify(vec![]).unwrap().entry().is_none());
    }
    #[test]
    fn rejects_forward_use() {
        let mut f = simple();
        f.blocks[0].instructions[0].operation = Operation::Negate(Register(0));
        assert!(verify(vec![f]).unwrap_err().0.contains("dominate"));
    }
    #[test]
    fn rejects_wrong_return() {
        let mut f = simple();
        f.result_type = Type::Bool;
        assert!(verify(vec![f]).is_err());
    }
    #[test]
    fn rejects_missing_and_duplicate_defs() {
        let mut f = simple();
        f.blocks[0].instructions.clear();
        assert!(verify(vec![f]).is_err());
        let mut f = simple();
        let duplicate = f.blocks[0].instructions[0].clone();
        f.blocks[0].instructions.push(duplicate);
        assert!(verify(vec![f]).is_err());
    }
    #[test]
    fn rejects_invalid_edges_and_constants() {
        let mut f = simple();
        f.blocks[0].terminator = Terminator::Jump {
            target: BlockId(999),
            arguments: vec![],
        };
        assert!(verify(vec![f]).is_err());
        let mut f = simple();
        f.blocks[0].instructions[0].operation = Operation::Integer {
            radix: 10,
            digits: "0xZZ".into(),
        };
        assert!(verify(vec![f]).is_err());
    }
    #[test]
    fn rejects_duplicate_functions() {
        let f = simple();
        assert!(verify(vec![f.clone(), f]).is_err());
    }
    #[test]
    fn rejects_non_dominating_branch_value() {
        let mut f = simple();
        let s = f.span;
        f.registers[0].ty = Type::Bool;
        f.blocks[0].instructions[0].operation = Operation::Bool(true);
        f.registers.push(RegisterInfo {
            ty: Type::Int,
            span: s,
            name: None,
        });
        f.blocks[0].terminator = Terminator::Branch {
            condition: Register(0),
            yes: BlockId(1),
            no: BlockId(2),
        };
        f.blocks.push(Block {
            parameters: vec![],
            instructions: vec![Instruction {
                destination: Register(1),
                operation: Operation::Integer {
                    radix: 10,
                    digits: "1".into(),
                },
                span: s,
            }],
            terminator: Terminator::Jump {
                target: BlockId(2),
                arguments: vec![],
            },
        });
        f.blocks.push(Block {
            parameters: vec![],
            instructions: vec![],
            terminator: Terminator::Return(Register(1)),
        });
        assert!(verify(vec![f]).unwrap_err().0.contains("dominate"));
    }
}
