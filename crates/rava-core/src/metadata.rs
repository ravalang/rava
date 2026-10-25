//! Validated semantic roles for normalized functional data layouts.
use super::*;
use crate::verification::Check as V;
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum TypeRole {
    Nominal = 0,
    Option = 1,
    Outcome = 2,
    Pair = 3,
    List = 4,
    Function = 5,
    Nat = 6,
    Index = 7,
    Position = 8,
    Set = 9,
    Dictionary = 10,
    Group = 11,
    Validated = 12,
    Assessment = 13,
    RuleViolation = 14,
    Concern = 15,
    Text = 16,
    DuplicateKey = 17,
    DataNode = 18,
    DataTree = 19,
    FiniteDecimal = 20,
    Selector = 21,
    SelectorStep = 22,
    SelectorError = 23,
    SelectionAmbiguity = 24,
    Codec = 25,
    TreeSchema = 26,
    ValidatedTree = 27,
    SchemaDiagnostic = 28,
    SelectorIssue = 29,
    SelectionIssue = 30,
    SchemaIssue = 31,
    JsonIssue = 32,
    RuntimeOpaque = 33,
    RuntimeRecord = 34,
    RuntimeVariant = 35,
    Json = 36,
    Arguments = 37,
    Generator = 38,
    EnvironmentGrant = 39,
    Deadline = 40,
    Digest = 41,
    Authenticator = 42,
    VerificationKey = 43,
    Signature = 44,
    SealedBytes = 45,
    PasswordRecord = 46,
    Identifier = 47,
    EntropyGrant = 48,
    SecretGrant = 49,
    SecretExportGrant = 50,
    Pattern = 51,
    Replacement = 52,
    Cookie = 56,
    HeaderValue = 55,
    HeaderName = 54,
    Url = 53,
    /// What decided a failed rule: the false part, the counts, the bound and the positions.
    RuleEvidence = 57,
    HttpGrant = 58,
    DatabaseGrant = 59,
    HttpListener = 60,
}
impl TypeRole {
    /// A bundled opaque carrier's role (`standard::CARRIERS`).
    pub fn is_carrier(self) -> bool {
        crate::standard::carrier_role(self as u8).is_some()
    }
    pub fn from_code(value: u8) -> Result<Self, VerificationError> {
        match value {
            0 => Ok(Self::Nominal),
            1 => Ok(Self::Option),
            2 => Ok(Self::Outcome),
            3 => Ok(Self::Pair),
            4 => Ok(Self::List),
            5 => Ok(Self::Function),
            6 => Ok(Self::Nat),
            7 => Ok(Self::Index),
            8 => Ok(Self::Position),
            9 => Ok(Self::Set),
            10 => Ok(Self::Dictionary),
            11 => Ok(Self::Group),
            12 => Ok(Self::Validated),
            13 => Ok(Self::Assessment),
            14 => Ok(Self::RuleViolation),
            15 => Ok(Self::Concern),
            16 => Ok(Self::Text),
            17 => Ok(Self::DuplicateKey),
            18 => Ok(Self::DataNode),
            19 => Ok(Self::DataTree),
            20 => Ok(Self::FiniteDecimal),
            21 => Ok(Self::Selector),
            22 => Ok(Self::SelectorStep),
            23 => Ok(Self::SelectorError),
            24 => Ok(Self::SelectionAmbiguity),
            25 => Ok(Self::Codec),
            26 => Ok(Self::TreeSchema),
            27 => Ok(Self::ValidatedTree),
            28 => Ok(Self::SchemaDiagnostic),
            29 => Ok(Self::SelectorIssue),
            30 => Ok(Self::SelectionIssue),
            31 => Ok(Self::SchemaIssue),
            32 => Ok(Self::JsonIssue),
            33 => Ok(Self::RuntimeOpaque),
            34 => Ok(Self::RuntimeRecord),
            35 => Ok(Self::RuntimeVariant),
            36 => Ok(Self::Json),
            37 => Ok(Self::Arguments),
            38 => Ok(Self::Generator),
            39 => Ok(Self::EnvironmentGrant),
            40 => Ok(Self::Deadline),
            41 => Ok(Self::Digest),
            42 => Ok(Self::Authenticator),
            43 => Ok(Self::VerificationKey),
            44 => Ok(Self::Signature),
            45 => Ok(Self::SealedBytes),
            46 => Ok(Self::PasswordRecord),
            47 => Ok(Self::Identifier),
            48 => Ok(Self::EntropyGrant),
            49 => Ok(Self::SecretGrant),
            50 => Ok(Self::SecretExportGrant),
            51 => Ok(Self::Pattern),
            52 => Ok(Self::Replacement),
            56 => Ok(Self::Cookie),
            55 => Ok(Self::HeaderValue),
            54 => Ok(Self::HeaderName),
            53 => Ok(Self::Url),
            57 => Ok(Self::RuleEvidence),
            58 => Ok(Self::HttpGrant),
            59 => Ok(Self::DatabaseGrant),
            60 => Ok(Self::HttpListener),

            _ => Err(err(V::UnknownNormalizedTypeRole)),
        }
    }
}
#[derive(Clone, Debug)]
pub struct TypeMetadata {
    pub semantics: Option<crate::concepts::TypeSemantics>,
    pub ty: Type,
    pub role: TypeRole,
    pub display_name: String,
    pub nominal: Option<NominalIdentity>,
    pub form: Option<rava_source::identity::InlineType>,
    pub rule_public: Option<bool>,
}

/// Exact declaration and referenced argument kinds, independent of display labels.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NominalIdentity {
    pub declaration: rava_source::identity::SymbolKey,
    pub arguments: Vec<u32>,
    pub public: bool,
}

mod forms;
pub use forms::validate_runtime_type_form;

/// Checked rule identity travels independently of Validated instantiation, so
/// Assessment-only programs retain the same rule provenance.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleMetadata {
    pub key: rava_source::identity::SymbolKey,
    pub fingerprint: String,
    pub public: bool,
    pub subject: u32,
}
impl RuleMetadata {
    /// Count the private UTF-8 transport before allocating its encoded body.
    pub fn encoded_len(&self, maximum: usize) -> Result<usize, VerificationError> {
        struct Count {
            length: usize,
            maximum: usize,
        }
        impl std::io::Write for Count {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.length = self
                    .length
                    .checked_add(bytes.len())
                    .filter(|n| *n <= self.maximum)
                    .ok_or_else(|| std::io::Error::other("rule metadata byte limit"))?;
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        self.key
            .field_bytes(maximum)
            .map_err(|_| err(V::RuleMetadataIdentityOrSubjectIsInvalid))?;
        let mut count = Count { length: 0, maximum };
        serde_json::to_writer(&mut count, self)
            .map_err(|_| err(V::TypeMetadataLabelBudgetOrContentIsInvalid))?;
        Ok(count.length)
    }
}
impl VerifiedProgram {
    pub fn with_rules(mut self, rules: Vec<RuleMetadata>) -> Result<Self, VerificationError> {
        if self.concepts.is_some() && rules != self.rules {
            return Err(err(V::RuleMetadataIdentityOrSubjectIsInvalid));
        }
        self.rules = rules;
        verify_metadata(&self, self.metadata())?;
        Ok(self)
    }
}

pub fn verify_with_metadata(
    functions: Vec<Function>,
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    metadata: Vec<TypeMetadata>,
) -> Result<VerifiedProgram, VerificationError> {
    reject_semantic_work(&functions)?;
    if metadata.iter().any(|m| m.semantics.is_some()) {
        return Err(err(V::ConceptProfileRequired));
    }
    let mut program = verify_data_structure(functions, records, variants)?;
    program.metadata = metadata;
    verify_metadata(&program, program.metadata())?;
    collections::verify_operations(&program)?;
    resource_flow::verify(&program)?;
    Ok(program)
}
/// Verify linked compilation units against their retained, original source revisions.
pub fn verify_with_sources(
    functions: Vec<Function>,
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    metadata: Vec<TypeMetadata>,
    sources: &[std::sync::Arc<rava_source::SourceSnapshot>],
) -> Result<VerifiedProgram, VerificationError> {
    reject_semantic_work(&functions)?;
    if metadata.iter().any(|m| m.semantics.is_some()) {
        return Err(err(V::ConceptProfileRequired));
    }
    if sources.is_empty() {
        return Err(err(V::LinkedVerificationRequiresSourceSnapshots));
    }
    let mut program = verify_data_structure_sources(functions, records, variants, sources)?;
    program.metadata = metadata;
    verify_metadata(&program, program.metadata())?;
    collections::verify_operations(&program)?;
    resource_flow::verify(&program)?;
    Ok(program)
}
fn reject_semantic_work(functions: &[Function]) -> Result<(), VerificationError> {
    for function in functions {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            if matches!(
                instruction.operation,
                Operation::BeginSemanticWork
                    | Operation::SemanticWorkTick
                    | Operation::EndSemanticWork
            ) {
                return Err(err(V::ConceptProfileRequired)
                    .at(instruction.span)
                    .in_function(&function.name));
            }
        }
    }
    Ok(())
}
pub(crate) fn verify_metadata(
    program: &VerifiedProgram,
    metadata: &[TypeMetadata],
) -> Result<(), VerificationError> {
    let mut indexed = BTreeMap::new();
    let mut bytes = 0usize;
    let mut builtin_identities = std::collections::BTreeSet::new();
    for meta in metadata {
        if !valid_data_type(meta.ty, program.records(), program.variants())
            || !matches!(meta.ty, Type::Record(_) | Type::Variant(_))
        {
            return Err(err(V::TypeMetadataRequiresADeclaredNominalIdentity));
        }
        if indexed.insert(meta.ty.native_kind(), meta).is_some() {
            return Err(err(V::DuplicateTypeMetadata));
        }
        if let Some(nominal) = &meta.nominal {
            nominal
                .declaration
                .field_bytes(16_384)
                .map_err(|_| err(V::TypeMetadataLabelBudgetOrContentIsInvalid))?;
            if nominal.arguments.len() > MAX_PARAMETERS
                || nominal.arguments.iter().any(|kind| {
                    *kind > 4
                        && resources::Schema::fields(program, *kind).is_none()
                        && resources::Schema::cases(program, *kind).is_none()
                })
            {
                return Err(err(V::TypeMetadataRequiresADeclaredNominalIdentity));
            }
            bytes = bytes
                .saturating_add(nominal.declaration.field_bytes(16_384).unwrap_or(16_385))
                .saturating_add(nominal.arguments.len().saturating_mul(4));
        }
        if meta.form.is_none() && meta.rule_public.is_some() {
            return Err(err(V::TypeMetadataRequiresADeclaredNominalIdentity));
        }
        if let Some(form) = &meta.form {
            validate_runtime_type_form(program, meta.ty.native_kind())?;
            bytes = bytes.saturating_add(
                form.encoded_len(65_536)
                    .map_err(|_| err(V::TypeMetadataLabelBudgetOrContentIsInvalid))?,
            );
        }
        if matches!(
            meta.role,
            TypeRole::RuntimeOpaque
                | TypeRole::RuntimeRecord
                | TypeRole::RuntimeVariant
                | TypeRole::Text
        ) && !builtin_identities.insert(&meta.display_name)
        {
            return Err(err(V::DuplicateBuiltinNominalIdentity));
        }
        bytes = bytes.saturating_add(meta.display_name.len() + 32);
        if meta.display_name.is_empty()
            || meta.display_name.len() > 16_384
            || meta.display_name.chars().any(char::is_control)
            || bytes > 1_048_576
        {
            return Err(err(V::TypeMetadataLabelBudgetOrContentIsInvalid));
        }
    }
    let capacity = if program.rules().is_empty() {
        0
    } else {
        program
            .rules()
            .len()
            .max(8)
            .checked_next_power_of_two()
            .ok_or_else(|| err(V::TypeMetadataLabelBudgetOrContentIsInvalid))?
    };
    bytes =
        bytes.saturating_add(capacity.saturating_mul(std::mem::size_of::<(RuleMetadata, usize)>()));
    if bytes > 1_048_576 {
        return Err(err(V::TypeMetadataLabelBudgetOrContentIsInvalid));
    }
    let mut rule_subjects = BTreeMap::new();
    let mut rule_identities = BTreeMap::new();
    for rule in program.rules() {
        use rava_source::identity::{SymbolKind, valid_digest};
        if rule.key.kind != SymbolKind::Rule
            || !valid_digest(&rule.fingerprint)
            || rule.subject > 4
                && indexed
                    .get(&rule.subject)
                    .is_none_or(|meta| meta.form.is_none())
        {
            return Err(err(V::RuleMetadataIdentityOrSubjectIsInvalid));
        }
        rule.encoded_len(65_536)?;
        if rule_subjects
            .insert((&rule.key, rule.subject), ())
            .is_some()
        {
            return Err(err(V::DuplicateRuleMetadata));
        }
        if let Some((fingerprint, public)) =
            rule_identities.insert(&rule.key, (&rule.fingerprint, rule.public))
            && (fingerprint != &rule.fingerprint || public != rule.public)
        {
            return Err(err(V::RuleMetadataIdentityOrSubjectIsInvalid));
        }
        bytes = bytes
            .saturating_add(
                rule.key
                    .field_bytes(65_536)
                    .map_err(|_| err(V::RuleMetadataIdentityOrSubjectIsInvalid))?,
            )
            .saturating_add(rule.fingerprint.len());
        if bytes > 1_048_576 {
            return Err(err(V::TypeMetadataLabelBudgetOrContentIsInvalid));
        }
    }
    let role = |ty: Type| {
        indexed
            .get(&ty.native_kind())
            .map_or(TypeRole::Nominal, |m| m.role)
    };
    for meta in metadata {
        match meta.role {
            TypeRole::Arguments
            | TypeRole::Generator
            | TypeRole::EnvironmentGrant
            | TypeRole::Deadline
            | TypeRole::Digest
            | TypeRole::Authenticator
            | TypeRole::VerificationKey
            | TypeRole::Signature
            | TypeRole::SealedBytes
            | TypeRole::PasswordRecord
            | TypeRole::Identifier
            | TypeRole::EntropyGrant
            | TypeRole::SecretGrant
            | TypeRole::SecretExportGrant
            | TypeRole::HttpGrant
            | TypeRole::DatabaseGrant
            | TypeRole::HttpListener
            | TypeRole::Url
            | TypeRole::HeaderName
            | TypeRole::HeaderValue
            | TypeRole::Cookie
            | TypeRole::Pattern
            | TypeRole::Replacement => {
                let carrier = crate::standard::carrier_role(meta.role as u8)
                    .expect("every carrier role has a carrier");
                crate::standard::validate_pattern(
                    program,
                    &resources::Pattern::parse(carrier.public),
                    meta.ty.native_kind(),
                )?;
            }
            TypeRole::Set
            | TypeRole::Dictionary
            | TypeRole::Group
            | TypeRole::Validated
            | TypeRole::Assessment
            | TypeRole::RuleViolation
            | TypeRole::Concern
            | TypeRole::RuleEvidence
            | TypeRole::DuplicateKey => {
                let Type::Record(id) = meta.ty else {
                    return Err(err(V::NarrativeRoleRequiresARecord));
                };
                let fields = &program.records()[id.0].fields;
                let names: Vec<_> = fields.iter().map(|f| f.name.as_str()).collect();
                let expected: &[&str] = match meta.role {
                    TypeRole::Set => &["values"],
                    TypeRole::Dictionary => &["entries"],
                    TypeRole::Group => &["key", "items"],
                    TypeRole::Validated => &["value"],
                    TypeRole::Assessment => &["value", "concerns"],
                    TypeRole::RuleViolation => &[
                        "subject",
                        "rule_name",
                        "rule_fingerprint",
                        "explanation",
                        "evidence",
                    ],
                    TypeRole::Concern => {
                        &["rule_name", "rule_fingerprint", "explanation", "evidence"]
                    }
                    TypeRole::RuleEvidence => &["part", "checked", "held", "needed", "positions"],
                    TypeRole::DuplicateKey => &["key"],
                    _ => unreachable!(),
                };
                if names != expected {
                    return Err(err(V::NarrativeRoleFieldLayoutMismatch));
                }
                match meta.role {
                    TypeRole::Set | TypeRole::Dictionary => {
                        if role(fields[0].ty) != TypeRole::List {
                            return Err(err(V::CarrierRequiresListStorage));
                        }
                    }
                    TypeRole::Group => {
                        if role(fields[1].ty) != TypeRole::List {
                            return Err(err(V::GroupItemsRequireList));
                        }
                    }
                    TypeRole::Assessment => {
                        if role(fields[1].ty) != TypeRole::List {
                            return Err(err(V::AssessmentConcernsRequireList));
                        }
                    }
                    TypeRole::RuleViolation | TypeRole::Concern => {
                        let i = usize::from(meta.role == TypeRole::RuleViolation);
                        if fields[i].ty != Type::String
                            || fields[i + 1].ty != Type::String
                            || role(fields[i + 2].ty) != TypeRole::Text
                            || role(fields[i + 3].ty) != TypeRole::RuleEvidence
                        {
                            return Err(err(
                                V::RuleReportingFieldsRequireStringIdentityAndTextExplanation,
                            ));
                        }
                    }
                    _ => {}
                }
            }
            TypeRole::Json
            | TypeRole::DataNode
            | TypeRole::DataTree
            | TypeRole::FiniteDecimal
            | TypeRole::Selector
            | TypeRole::SelectorStep
            | TypeRole::SelectorError
            | TypeRole::SelectionAmbiguity
            | TypeRole::Codec
            | TypeRole::TreeSchema
            | TypeRole::ValidatedTree
            | TypeRole::SchemaDiagnostic
            | TypeRole::SelectorIssue
            | TypeRole::SelectionIssue
            | TypeRole::SchemaIssue
            | TypeRole::JsonIssue => {
                data::verify_role(program, meta.ty, meta.role)?;
            }
            TypeRole::Text
            | TypeRole::RuntimeOpaque
            | TypeRole::RuntimeRecord
            | TypeRole::RuntimeVariant => {
                resources::verify_shape(program, meta.ty)?;
            }
            TypeRole::Nominal => {}
            TypeRole::Option | TypeRole::Outcome | TypeRole::List | TypeRole::Function => {
                let Type::Variant(id) = meta.ty else {
                    return Err(err(V::TaggedTypeRoleRequiresAVariant));
                };
                let cases = &program.variants()[id.0].cases;
                let valid = match meta.role {
                    TypeRole::Option => {
                        cases.len() == 2
                            && cases[0].name == "Present"
                            && cases[0].payload.is_some()
                            && cases[1].name == "Absent"
                            && cases[1].payload.is_none()
                    }
                    TypeRole::Outcome => {
                        cases.len() == 2
                            && cases[0].name == "Perfect"
                            && cases[1].name == "Imperfect"
                            && cases.iter().all(|c| c.payload.is_some())
                    }
                    TypeRole::Function => {
                        cases
                            .first()
                            .is_some_and(|c| c.name == "Invalid" && c.payload.is_none())
                            && cases.iter().skip(1).all(|c| {
                                c.payload.is_none() || matches!(c.payload, Some(Type::Record(_)))
                            })
                    }
                    TypeRole::List => {
                        if cases.len() != 2
                            || cases[0].name != "Empty"
                            || cases[0].payload.is_some()
                            || cases[1].name != "Cons"
                        {
                            false
                        } else if let Some(Type::Record(link)) = cases[1].payload {
                            let fields = &program.records()[link.0].fields;
                            fields.len() == 2
                                && fields[0].name == "left"
                                && fields[1].name == "right"
                                && fields[1].ty == meta.ty
                                && role(Type::Record(link)) == TypeRole::Pair
                        } else {
                            false
                        }
                    }
                    _ => unreachable!(),
                };
                if !valid {
                    return Err(err(V::TaggedLayoutDoesNotMatchItsFunctionalRole));
                }
            }
            TypeRole::Pair | TypeRole::Nat | TypeRole::Index | TypeRole::Position => {
                let Type::Record(id) = meta.ty else {
                    return Err(err(V::ProductTypeRoleRequiresARecord));
                };
                let fields = &program.records()[id.0].fields;
                let valid = match meta.role {
                    TypeRole::Pair => {
                        fields.len() == 2 && fields[0].name == "left" && fields[1].name == "right"
                    }
                    TypeRole::Nat => {
                        fields.len() == 1 && fields[0].name == "value" && fields[0].ty == Type::Int
                    }
                    TypeRole::Index | TypeRole::Position => {
                        fields.len() == 1
                            && fields[0].name == "value"
                            && role(fields[0].ty) == TypeRole::Nat
                    }
                    _ => unreachable!(),
                };
                if !valid {
                    return Err(err(V::RecordLayoutDoesNotMatchItsFunctionalRole));
                }
            }
        }
    }
    for function in program.functions() {
        for block in &function.blocks {
            for instruction in &block.instructions {
                let private = match &instruction.operation {
                    Operation::ConstructRecord { record, .. }
                        if role(Type::Record(*record)) == TypeRole::Text =>
                    {
                        true
                    }
                    Operation::ConstructRecord { record, .. }
                    | Operation::ProjectField { record, .. } => {
                        let role = role(Type::Record(*record));
                        matches!(role, TypeRole::RuntimeOpaque | TypeRole::Json)
                            || role.is_carrier()
                    }
                    _ => false,
                };
                if private {
                    return Err(err(V::OpaqueRuntimeRepresentationIsPrivate));
                }
            }
        }
    }
    for meta in metadata {
        if meta.role == TypeRole::Function
            && resources::contains_affine(program, meta.ty.native_kind())?
        {
            return Err(err(V::ReusableClosureCannotCaptureAnAffineOwner));
        }
    }
    let mut parents: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (index, record) in program.records().iter().enumerate() {
        let parent = Type::Record(RecordId(index)).native_kind();
        for field in &record.fields {
            parents
                .entry(field.ty.native_kind())
                .or_default()
                .push(parent);
        }
    }
    for (index, variant) in program.variants().iter().enumerate() {
        let parent = Type::Variant(VariantId(index)).native_kind();
        for case in &variant.cases {
            if let Some(child) = case.payload {
                parents.entry(child.native_kind()).or_default().push(parent);
            }
        }
    }
    let mut forbidden: BTreeSet<u32> = metadata
        .iter()
        .filter(|m| {
            m.role == TypeRole::Function
                || crate::standard::carrier_role(m.role as u8)
                    .is_some_and(|carrier| !carrier.equality)
                || m.role == TypeRole::RuntimeOpaque
                    && ![
                        "Bytes",
                        "RelativePath",
                        "CivilTime",
                        "Duration",
                        "Instant",
                        "Html",
                        "Markdown",
                        "Ui",
                        "SafeUrl",
                    ]
                    .contains(&m.display_name.as_str())
        })
        .map(|m| m.ty.native_kind())
        .collect();
    let mut pending: VecDeque<u32> = forbidden.iter().copied().collect();
    while let Some(kind) = pending.pop_front() {
        for parent in parents.get(&kind).into_iter().flatten() {
            if forbidden.insert(*parent) {
                pending.push_back(*parent);
            }
        }
    }
    for meta in metadata {
        let Type::Record(id) = meta.ty else {
            continue;
        };
        let fields = &program.records()[id.0].fields;
        let list_element = |ty: Type| -> Result<Type, VerificationError> {
            if role(ty) != TypeRole::List {
                return Err(err(V::CarrierFieldRequiresAList));
            }
            let Type::Variant(id) = ty else {
                return Err(err(V::ListRequiresTaggedLayout));
            };
            let Some(Type::Record(link)) = program.variants()[id.0].cases[1].payload else {
                return Err(err(V::ListLinkIsMissing));
            };
            Ok(program.records()[link.0].fields[0].ty)
        };
        match meta.role {
            TypeRole::Set => {
                if forbidden.contains(&list_element(fields[0].ty)?.native_kind()) {
                    return Err(err(V::SetElementsMustSupportStructuralEquality));
                }
            }
            TypeRole::Dictionary => {
                let pair = list_element(fields[0].ty)?;
                if role(pair) != TypeRole::Pair {
                    return Err(err(V::DictionaryStorageRequiresPairs));
                }
                let Type::Record(id) = pair else {
                    return Err(err(V::PairLayoutRequired));
                };
                let key = program.records()[id.0].fields[0].ty;
                if forbidden.contains(&key.native_kind()) {
                    return Err(err(V::DictionaryKeysMustSupportStructuralEquality));
                }
            }
            TypeRole::Assessment => {
                if role(list_element(fields[1].ty)?) != TypeRole::Concern {
                    return Err(err(V::AssessmentConcernsRequireConcernElements));
                }
            }
            TypeRole::Group if forbidden.contains(&fields[0].ty.native_kind()) => {
                return Err(err(V::GroupKeysMustSupportStructuralEquality));
            }
            _ => {}
        }
    }
    for function in program.functions() {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if let Operation::Compare(_, left, _) = instruction.operation
                    && forbidden.contains(&function.registers[left.0].ty.native_kind())
                {
                    return Err(err(V::FunctionContainingDataHasNoStructuralComparison));
                }
            }
        }
    }
    Ok(())
}
