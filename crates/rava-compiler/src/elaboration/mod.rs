//! Symbolic checking and lowering of the functional language into the native core.
use super::issue;
use rava_source::{Diagnostic, Span};
use rava_syntax as ast;
use std::collections::{BTreeMap, BTreeSet};
mod check;
pub(crate) mod checked_rows;
pub(crate) mod concept_projection;
mod concepts;
mod constants;
mod control_diagnostics;
pub(super) mod diagnostics;
mod document_diagnostics;
mod editor_bindings;
mod editor_calls;
pub(crate) mod export;
pub(crate) mod interface_concepts;
pub(crate) mod markup;
mod narrative;
mod narrative_diagnostics;
mod normalize;
mod obligations;
mod ownership;
mod ownership_diagnostics;
mod partial;
pub(crate) mod presentation;
mod primitives;
mod resolution_diagnostics;
mod resources;
mod rule_explanation;
mod rule_identity;
mod semantic;
pub(crate) mod source_origins;
mod task_ownership;
pub(crate) mod tree;
pub(crate) mod type_diagnostics;
mod types;
use types::*;

const MAX_INFERENCE_WORK: usize = 2_000_000;
const MAX_TYPE_DEPTH: usize = 128;
const MAX_MATERIALIZED_TYPE_NODES: usize = 16_384;
const MAX_TYPE_VARIABLES: usize = 65_536;
const MAX_SPECIALIZATIONS: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Ty {
    Int,
    Number,
    String,
    Bool,
    Unit,
    Never,
    Var(usize),
    Rigid {
        id: usize,
        name: std::sync::Arc<str>,
    },
    Named(String, Vec<Ty>),
    Function(Vec<(String, Ty)>, Box<Ty>, u16),
}
impl Ty {
    fn rigid(id: usize, name: impl Into<std::sync::Arc<str>>) -> Self {
        Self::Rigid {
            id,
            name: name.into(),
        }
    }
    fn named(name: &str, args: Vec<Ty>) -> Self {
        Self::Named(name.into(), args)
    }
    fn option(value: Self) -> Self {
        Self::named("Option", vec![value])
    }
    fn outcome(value: Self, reason: Self) -> Self {
        Self::named("Outcome", vec![value, reason])
    }
    fn list(value: Self) -> Self {
        Self::named("List", vec![value])
    }
    fn pair(left: Self, right: Self) -> Self {
        Self::named("Pair", vec![left, right])
    }
    fn is_determined(&self) -> bool {
        match self {
            Self::Var(_) => false,
            Self::Named(_, arguments) => arguments.iter().all(Self::is_determined),
            Self::Function(parameters, result, _) => {
                parameters.iter().all(|(_, ty)| ty.is_determined()) && result.is_determined()
            }
            _ => true,
        }
    }
    fn display(&self) -> String {
        fn argument(ty: &Ty) -> String {
            if matches!(ty, Ty::Named(_, args) if !args.is_empty())
                || matches!(ty, Ty::Function(..))
            {
                format!("({})", ty.display())
            } else {
                ty.display()
            }
        }
        match self {
            Self::Int => "Int".into(),
            Self::Number => "Number".into(),
            Self::String => "String".into(),
            Self::Bool => "Bool".into(),
            Self::Unit => "Unit".into(),
            Self::Never => "Never".into(),
            Self::Var(_) => "an unresolved type".into(),
            Self::Rigid { name, .. } => name.to_string(),
            Self::Named(name, args) if name.starts_with("$Validated:") => format!(
                "Validated of ({}) by {}",
                args[0].display(),
                name.trim_start_matches("$Validated:")
            ),
            Self::Named(name, args) if args.is_empty() => {
                if let Some(carrier) = crate::standard_intrinsics::carrier_of(name) {
                    carrier.alias.into()
                } else {
                    name.clone()
                }
            }
            Self::Named(name, args) if name == "Outcome" => format!(
                "Outcome of {} because {}",
                argument(&args[0]),
                argument(&args[1])
            ),
            Self::Named(name, args) if name == "Pair" => {
                format!("Pair of {} and {}", argument(&args[0]), argument(&args[1]))
            }
            Self::Named(name, args)
                if matches!(name.as_str(), "List" | "Option" | "Set") && args.len() == 1 =>
            {
                format!(
                    "{name} of {}",
                    args.iter().map(argument).collect::<Vec<_>>().join(", ")
                )
            }
            Self::Named(name, args) if name == "Dictionary" => format!(
                "Dictionary of {} to {}",
                argument(&args[0]),
                argument(&args[1])
            ),
            Self::Named(name, args) => format!(
                "{name} of ({})",
                args.iter()
                    .map(Self::display)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Function(params, result, effects) => format!(
                "Function ({}) ret ({}) requires [{}]",
                params
                    .iter()
                    .map(|(l, t)| format!("{l} of {}", t.display()))
                    .collect::<Vec<_>>()
                    .join(", "),
                result.display(),
                effect_strings(*effects).join(", ")
            ),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Requirement {
    Equality,
    Order,
    /// Int or Number: subtraction, division, negation and numeric aggregates.
    Numeric,
    /// Int, Number or Nat: `+` and `*`, which are closed over the naturals
    /// (R010, Design 117).
    Additive,
    Collection,
}
impl Requirement {
    /// Whether the requirement asks for arithmetic rather than a comparison.
    fn arithmetic(self) -> bool {
        matches!(self, Self::Numeric | Self::Additive)
    }
}
#[derive(Clone, Debug)]
struct TypeRequirement {
    ty: Ty,
    requirement: Requirement,
    span: Span,
    operation: String,
    origin: Option<Span>,
    context: Option<(rava_source::diagnostic::FactValue, Span)>,
}
#[derive(Clone, Debug)]
struct Binding {
    id: usize,
    name: String,
    ty: Ty,
    span: Span,
    parameter: Option<std::sync::Arc<(String, String)>>,
    incomplete: bool,
}
#[derive(Clone, Debug)]
struct Parameter {
    label: String,
    binding: Binding,
}
#[derive(Clone, Debug)]
struct Signature {
    origins: std::sync::Arc<SignatureOrigins>,
    parameters: Vec<(String, Ty)>,
    result: Ty,
    effects: u16,
    rigids: Vec<usize>,
    generic_names: Vec<String>,
    constraints: Vec<(Ty, Requirement)>,
}
#[derive(Clone, Debug, Default)]
struct SignatureOrigins {
    name: String,
    parameters: BTreeMap<String, Span>,
    defaults: BTreeMap<String, ast::Expr>,
    result: Option<Span>,
    constraints: Vec<Span>,
    effects: Option<Span>,
}
#[derive(Clone, Debug)]
struct Function {
    source_origin: Option<source_origins::CheckedOrigin>,
    name: String,
    span: Span,
    signature: Signature,
    parameters: Vec<Parameter>,
    captures: Vec<Binding>,
    body: Vec<Statement>,
    lambda: bool,
}
#[derive(Clone, Debug)]
struct Expr {
    ty: Ty,
    kind: Kind,
    span: Span,
    exits: BTreeSet<Exit>,
}
#[derive(Clone, Debug)]
enum Kind {
    Missing(usize),
    Literal(ast::ExprKind),
    Binding(Binding),
    Construct {
        case: usize,
        payload: Option<Box<Expr>>,
    },
    Record(Vec<(String, Expr)>),
    Project(Box<Expr>, String, Span),
    List(Vec<Expr>),
    Pair(Box<Expr>, Box<Expr>),
    Unary(ast::Unary, Box<Expr>),
    Binary(ast::Binary, Box<Expr>, Box<Expr>),
    Call {
        target: Target,
        arguments: Vec<(String, Expr)>,
    },
    Function {
        target: Target,
        captures: Vec<Binding>,
    },
    Coerce(Box<Expr>),
    Conditional(Box<Expr>, Box<Expr>, Box<Expr>),
    Match {
        subject: Box<Expr>,
        arms: Vec<Arm>,
        target: usize,
    },
    Pipeline {
        initial: Box<Expr>,
        stages: Vec<(Binding, Expr)>,
        subject: Binding,
        result: Box<Expr>,
    },
    Repeat {
        state: Binding,
        initial: Box<Expr>,
        body: Vec<Statement>,
        target: usize,
    },
    Propagate(Box<Expr>, Ty),
    Extract(Box<Expr>, Option<Box<Expr>>),
}
#[derive(Clone, Debug)]
enum Target {
    Named(usize, Vec<Ty>),
    Local(Box<Expr>),
    Primitive(String, Signature),
    Standard(crate::standard_intrinsics::StandardIntrinsic, Signature),
    /// A native adapter operation's bridge binding (Design 61 section 3).
    Adapter(Box<crate::standard_intrinsics::AdapterBridge>, Signature),
}
#[derive(Clone, Debug)]
enum Statement {
    Let(Binding, Expr),
    Return(Expr),
    Yield(Expr, usize),
    Perform(Expr),
    Exit {
        kind: ast::LoopExit,
        target: usize,
        value: Option<Expr>,
        span: Span,
    },
    ForEach {
        item: Binding,
        index: Option<(Binding, bool)>,
        input: Expr,
        body: Vec<Statement>,
        target: usize,
        span: Span,
    },
}
#[derive(Clone, Debug)]
struct Arm {
    pattern: Pattern,
    guard: Option<Expr>,
    body: Vec<Statement>,
    span: Span,
}
#[derive(Clone, Debug)]
enum Pattern {
    Any(Span),
    Literal(ast::Expr),
    /// A name bound at a payload or pair position.
    Bind(Binding),
    Case {
        case: usize,
        payload: Option<Box<Pattern>>,
        span: Span,
    },
    Fields(Vec<(String, Binding)>, Span),
    Cons {
        head: Binding,
        tail: Binding,
        span: Span,
    },
    Pair {
        left: Box<Pattern>,
        right: Box<Pattern>,
        span: Span,
    },
}
impl Pattern {
    fn span(&self) -> Span {
        match self {
            Self::Any(span) | Self::Fields(_, span) => *span,
            Self::Literal(value) => value.span,
            Self::Bind(binding) => binding.span,
            Self::Case { span, .. } | Self::Cons { span, .. } | Self::Pair { span, .. } => *span,
        }
    }
    /// Every name the pattern binds, left to right.
    fn bindings(&self) -> Vec<&Binding> {
        let mut out = Vec::new();
        let mut patterns = vec![self];
        while let Some(pattern) = patterns.pop() {
            match pattern {
                Self::Bind(binding) => out.push(binding),
                Self::Case {
                    payload: Some(payload),
                    ..
                } => patterns.push(payload),
                Self::Fields(fields, _) => out.extend(fields.iter().map(|(_, b)| b)),
                Self::Cons { head, tail, .. } => out.extend([head, tail]),
                Self::Pair { left, right, .. } => patterns.extend([&**right, &**left]),
                Self::Any(_) | Self::Literal(_) | Self::Case { payload: None, .. } => {}
            }
        }
        out
    }
    /// Every name the pattern binds, left to right, for in-place updates.
    fn bindings_mut(&mut self) -> Vec<&mut Binding> {
        let mut out = Vec::new();
        let mut patterns = vec![self];
        while let Some(pattern) = patterns.pop() {
            match pattern {
                Self::Bind(binding) => out.push(binding),
                Self::Case {
                    payload: Some(payload),
                    ..
                } => patterns.push(payload),
                Self::Fields(fields, _) => out.extend(fields.iter_mut().map(|(_, b)| b)),
                Self::Cons { head, tail, .. } => out.extend([head, tail]),
                Self::Pair { left, right, .. } => {
                    patterns.push(right);
                    patterns.push(left);
                }
                Self::Any(_) | Self::Literal(_) | Self::Case { payload: None, .. } => {}
            }
        }
        out
    }
    /// Whether every value of the position's type matches: names, `_`, field
    /// patterns and pairs of such patterns.
    fn irrefutable(&self) -> bool {
        match self {
            Self::Any(_) | Self::Bind(_) | Self::Fields(..) => true,
            Self::Pair { left, right, .. } => left.irrefutable() && right.irrefutable(),
            Self::Literal(_) | Self::Case { .. } | Self::Cons { .. } => false,
        }
    }
    /// Whether a part below the top level can fail to match, so that values
    /// of the arm's top-level case may still reach later arms (Design 117).
    fn nested_refutable(&self) -> bool {
        match self {
            Self::Case {
                payload: Some(payload),
                ..
            } => !payload.irrefutable(),
            Self::Pair { .. } => !self.irrefutable(),
            _ => false,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Exit {
    Local,
    Return,
    Yield(usize),
    Next(usize),
    Finish(usize),
    Skip(usize),
    Stop(usize),
}
fn local() -> BTreeSet<Exit> {
    BTreeSet::from([Exit::Local])
}
fn sequence(a: &BTreeSet<Exit>, b: &BTreeSet<Exit>) -> BTreeSet<Exit> {
    let mut result = a.clone();
    if result.remove(&Exit::Local) {
        result.extend(b);
    }
    result
}
#[derive(Clone)]
struct ControlOrigin {
    state: Option<Span>,
    result: Option<Span>,
}
#[derive(Clone)]
struct Context {
    source_origin: Option<source_origins::CheckedOrigin>,
    depth: usize,
    binding_depths: BTreeMap<usize, usize>,
    producing: Option<String>,
    return_expectation: Option<diagnostics::Expectation>,
    bindings: BTreeMap<String, Binding>,
    locals: BTreeSet<String>,
    used: BTreeSet<usize>,
    generic_names: BTreeMap<String, Ty>,
    rigids: Vec<usize>,
    result: Ty,
    effects: u16,
    in_guard: bool,
    effects_origin: Option<Span>,
    pure_context: Option<String>,
    yield_target: Option<(usize, Ty)>,
    control_origins: BTreeMap<usize, ControlOrigin>,
    repeats: Vec<(usize, Ty, Ty)>,
    fors: Vec<usize>,
}
impl Context {
    fn insert_binding(&mut self, name: String, binding: Binding) {
        self.binding_depths.entry(binding.id).or_insert(self.depth);
        self.bindings.insert(name, binding);
    }
}
#[derive(Clone)]
struct Checker<'a> {
    source_ordinals: BTreeMap<rava_source::identity::SymbolKey, usize>,
    standard_intrinsics: crate::standard_intrinsics::Calls,
    assistance_enabled: bool,
    assistance_work: std::cell::Cell<usize>,
    contextual_numbers: bool,
    analyzing: bool,
    diagnostics: Vec<Diagnostic>,
    holes: Vec<diagnostics::Hole>,
    globals: BTreeMap<String, Binding>,
    checking_constants: Vec<(usize, Span)>,
    initialization: Vec<String>,
    rules: BTreeMap<String, narrative::RuleInfo>,
    checked_headers: checked_rows::headers::CheckedHeaderTypes,
    imported_functions: checked_rows::headers::ImportedFunctionSlots,
    imported_headers: checked_rows::headers::ImportedHeaderState,
    narrative_type_requests: std::cell::RefCell<Vec<(Ty, Span)>>,
    query_origins: Vec<(String, Span, String, Ty, Ty, Ty, bool)>,
    argument_origins: Vec<(Span, String, Span)>,
    semantic_origins: std::cell::RefCell<semantic::Origins>,
    generic_origins: BTreeMap<usize, Span>,
    rigid_names: BTreeMap<usize, std::sync::Arc<str>>,
    editor_bindings: Option<Vec<Binding>>,
    editor_calls: Option<std::sync::Arc<std::sync::Mutex<editor_calls::CallStore>>>,
    incomplete_reads: usize,
    module: checked_rows::ModuleStorage<'a>,
    solver: Solver,
    signatures: Vec<Result<Signature, Diagnostic>>,
    invalid_types: BTreeMap<String, Diagnostic>,
    invalid_vocabulary: BTreeMap<(rava_source::FileId, String, String), Diagnostic>,
    failed_globals: BTreeMap<String, Diagnostic>,
    functions: Vec<Option<Function>>,
    borrowed_parameters: BTreeMap<String, BTreeSet<String>>,
    names: BTreeMap<String, usize>,
    declarations: BTreeMap<String, Declaration>,
    aliases: BTreeMap<String, ast::AliasDeclaration>,
    constructors: BTreeMap<String, Vec<(String, usize)>>,
    rigid_requirements: BTreeMap<usize, Requirement>,
    requirements: Vec<TypeRequirement>,
    concepts: BTreeMap<String, concepts::CheckedConcept>,
    comparison_safety: std::cell::RefCell<BTreeSet<usize>>,
    generic_instances: Vec<(usize, Vec<Ty>, Span)>,
    next_rigid: usize,
    next_binding: usize,
    next_target: usize,
}
#[derive(Clone)]
enum Declaration {
    Record(ast::RecordDeclaration),
    Variant(ast::VariantDeclaration),
}
impl Declaration {
    fn generics(&self) -> &[ast::TypeParameter] {
        match self {
            Self::Record(r) => &r.generics,
            Self::Variant(v) => &v.generics,
        }
    }
    fn span(&self) -> Span {
        match self {
            Self::Record(r) => r.span,
            Self::Variant(v) => v.span,
        }
    }
}

pub(super) struct Prepared {
    pub source_concepts: Vec<rava_core::concepts::SourceConcept>,
    pub concepts: BTreeMap<String, normalize::concepts::NormalizedConcept>,
    pub function_origins: BTreeMap<String, source_origins::NormalizedOrigin>,
    pub module: ast::Module,
    pub roles: Vec<(String, u8, String)>,
    pub nominals: BTreeMap<String, NormalizedNominal>,
    pub forms: BTreeMap<String, rava_source::identity::InlineType>,
    pub rule_public: BTreeMap<String, bool>,
    pub rules: Vec<NormalizedRule>,
    pub explanations: Vec<rava_core::NarrativeExplanation>,
    pub semantic_facts: Vec<rava_core::SemanticFact>,
}
pub(super) struct NormalizedNominal {
    pub origin: crate::standard_intrinsics::DeclarationOrigin,
    pub arguments: Vec<ast::Type>,
}
pub(super) struct NormalizedRule {
    pub origin: crate::standard_intrinsics::DeclarationOrigin,
    pub fingerprint: String,
    pub subject: ast::Type,
}
fn primitive_name(name: &str) -> bool {
    crate::catalog::primitive(name).is_some()
}
pub(crate) fn builtin_arity(name: &str) -> Option<usize> {
    if let Some(s) = rava_core::resources::shape(name) {
        return Some(s.generics.len());
    }
    match name {
        "Option" | "List" | "Set" | "Assessment" | "RuleViolation" | "DuplicateKey" | "Codec" => {
            Some(1)
        }
        "Outcome" | "Pair" | "Dictionary" | "Group" => Some(2),
        "Nat" | "Index" | "Position" | "ArithmeticIssue" | "RangeIssue" | "Concern" | "Text"
        | "RuleEvidence" | "AssessmentIssue" => Some(0),
        name if name.starts_with("$Validated:") => Some(1),
        name if tree::role(name).is_some() => Some(0),
        _ => None,
    }
}
fn effect_strings(effects: u16) -> Vec<String> {
    rava_core::EFFECT_NAMES
        .iter()
        .enumerate()
        .filter(|(i, _)| effects & (1 << i) != 0)
        .map(|(_, s)| s.to_string())
        .collect()
}
fn effects(
    checker: &Checker,
    names: &[String],
    spans: &[Span],
    fallback: Span,
) -> Result<u16, Diagnostic> {
    let mut result = 0;
    for (position, name) in names.iter().enumerate() {
        let span = spans.get(position).copied().unwrap_or(fallback);
        let Some(index) = checker
            .standard_intrinsics
            .profile
            .effect_names()
            .iter()
            .position(|n| *n == name)
        else {
            return Err(type_diagnostics::effect_name(
                checker, name, names, span, None,
            ));
        };
        let bit = 1 << index;
        if result & bit != 0 {
            return Err(type_diagnostics::effect_name(
                checker,
                name,
                names,
                span,
                Some(
                    names[..position]
                        .iter()
                        .position(|n| n == name)
                        .and_then(|i| spans.get(i).copied())
                        .unwrap_or(fallback),
                ),
            ));
        }
        result |= bit;
    }
    Ok(result)
}

/// Completion-only types inferred for the current recovered syntax prefix.
/// They do not form a verified program or a publishable semantic index.
pub(super) fn editor_binding_types(module: ast::Module) -> Vec<(Span, String)> {
    editor_binding_types_with_standard(module, &Default::default())
}

pub(super) fn editor_binding_types_with_standard(
    module: ast::Module,
    standard_intrinsics: &crate::standard_intrinsics::Calls,
) -> Vec<(Span, String)> {
    EditorReceivers::new(module, standard_intrinsics)
        .map(|context| context.inferred_bindings())
        .unwrap_or_default()
}

/// Canonical types retained only for current-snapshot editor queries.
#[derive(Clone, Debug)]
pub(super) struct EditorReceivers {
    module: ast::Module,
    standard: crate::standard_intrinsics::Calls,
    bindings: Vec<(Span, Ty)>,
    concepts: BTreeMap<String, concepts::CheckedConcept>,
    rules: BTreeMap<String, narrative::RuleInfo>,
    fields: std::sync::Arc<std::sync::Mutex<EditorFieldCache>>,
    contracts: std::sync::Arc<std::sync::Mutex<EditorContractCache>>,
    calls: std::sync::Arc<std::sync::Mutex<editor_calls::CallStore>>,
    headers: Option<editor_calls::Headers>,
}
#[derive(Debug, Default)]
struct EditorContractCache {
    values: BTreeMap<
        (Ty, rava_source::FileId, rava_source::RevisionId),
        crate::metadata::NamedTypeContract,
    >,
    bytes: usize,
}
#[derive(Debug, Default)]
struct EditorFieldCache {
    values: BTreeMap<(Ty, rava_source::FileId, rava_source::RevisionId), Vec<(String, Ty)>>,
    bytes: usize,
}
fn editor_type_bytes(ty: &Ty) -> usize {
    std::mem::size_of::<Ty>()
        + match ty {
            Ty::Named(name, arguments) => {
                name.len() + arguments.iter().map(editor_type_bytes).sum::<usize>()
            }
            Ty::Rigid { name, .. } => name.len(),
            Ty::Function(parameters, result, _) => {
                parameters
                    .iter()
                    .map(|(label, ty)| label.len() + editor_type_bytes(ty))
                    .sum::<usize>()
                    + editor_type_bytes(result)
            }
            _ => 0,
        }
}
impl EditorReceivers {
    pub(super) fn new(
        mut module: ast::Module,
        calls: &crate::standard_intrinsics::Calls,
    ) -> Option<Self> {
        let calls = &constants::initializers(&mut module, calls).ok()?;
        let mut checker = Checker::with_standard(&module, true, None, calls).ok()?;
        checker.assistance_enabled = false;
        checker.editor_bindings = Some(Vec::new());
        let editor_calls =
            std::sync::Arc::new(std::sync::Mutex::new(editor_calls::CallStore::default()));
        checker.editor_calls = Some(editor_calls.clone());
        let _ = checker.check_all();
        let bindings = checker
            .editor_bindings
            .as_ref()
            .into_iter()
            .flatten()
            .chain(
                checker
                    .globals
                    .values()
                    .filter(|binding| !checker.failed_globals.contains_key(&binding.name)),
            )
            .filter_map(|binding| {
                checker
                    .solver
                    .resolve_checked(&binding.ty, binding.span)
                    .ok()
                    .map(|ty| (binding.span, ty))
            })
            .collect();
        let headers = editor_calls::Headers::retain(&checker);
        let concepts = std::mem::take(&mut checker.concepts);
        let rules = std::mem::take(&mut checker.rules);
        drop(checker);
        Some(Self {
            module,
            standard: calls.clone(),
            bindings,
            concepts,
            rules,
            fields: Default::default(),
            contracts: Default::default(),
            calls: editor_calls,
            headers,
        })
    }

    pub(super) fn inferred_bindings(&self) -> Vec<(Span, String)> {
        self.bindings
            .iter()
            .filter_map(|(span, ty)| {
                presentation::Presentation::prepare(
                    presentation::Context {
                        names: self.standard.presentation.as_deref(),
                        ..Default::default()
                    },
                    *span,
                    &[ty],
                    &[],
                )
                .and_then(|names| names.ty(ty))
                .ok()
                .map(|text| (*span, text))
            })
            .collect()
    }

    pub(super) fn contract(
        &self,
        binding: Span,
        access: Span,
        known: &BTreeMap<rava_source::identity::InlineType, crate::metadata::NamedTypeContract>,
    ) -> Option<crate::metadata::NamedTypeContract> {
        let (_, ty) = self.bindings.iter().find(|(span, _)| *span == binding)?;
        if !partial::resolved(ty) || narrative::private_carrier(ty) {
            return None;
        }
        let key = (ty.clone(), access.file(), access.revision());
        if let Ok(cache) = self.contracts.lock()
            && let Some(contract) = cache.values.get(&key)
        {
            return Some(contract.clone());
        }
        let checker = self.resolver()?;
        let contract = export::editor_contract(&checker, ty, access, known)?;
        let requirements = [
            &contract.comparison.equality,
            &contract.comparison.order,
            &contract.safety.copyable,
            &contract.safety.comparison_safe,
            &contract.safety.transferable,
        ]
        .into_iter()
        .map(|e| match e {
            crate::metadata::Eligibility::Dependent { arguments, .. } => arguments.len(),
            _ => 0,
        })
        .sum::<usize>();
        let bytes = editor_type_bytes(ty)
            + std::mem::size_of_val(&contract)
            + requirements * std::mem::size_of::<crate::metadata::ArgumentRequirement>();
        if let Ok(mut cache) = self.contracts.lock()
            && cache.values.len() < 256
            && cache.bytes.saturating_add(bytes) <= 4 * 1024 * 1024
            && !cache.values.contains_key(&key)
        {
            cache.bytes += bytes;
            cache.values.insert(key, contract.clone());
        }
        Some(contract)
    }

    fn resolver(&self) -> Option<Checker<'_>> {
        let mut checker = Checker::with_standard(&self.module, true, None, &self.standard).ok()?;
        // Header initialization alone has no concept selection or rule identity.
        // These canonical facts came from this snapshot's existing inference
        // pass; readonly projection reuses them without checking bodies again.
        checker.concepts = self.concepts.clone();
        checker.rules = self.rules.clone();
        Some(checker)
    }

    fn field_set<'a>(
        &'a self,
        ty: &Ty,
        access: Span,
        resolver: &mut Option<Checker<'a>>,
    ) -> Option<Vec<(String, Ty)>> {
        if !partial::resolved(ty) || narrative::private_carrier(ty) {
            return None;
        }
        let key = (ty.clone(), access.file(), access.revision());
        if let Ok(cache) = self.fields.lock()
            && let Some(fields) = cache.values.get(&key)
        {
            return Some(fields.clone());
        }
        if resolver.is_none() {
            *resolver = Some(self.resolver()?);
        }
        let fields: Vec<_> = resolver
            .as_ref()?
            .source_fields(ty, access)
            .ok()?
            .into_iter()
            .map(|(name, ty, _)| (name, ty))
            .collect();
        // The cache holds canonical types and successful queries only. Once
        // bounded storage is full, later queries use the ordinary resolver.
        let bytes = editor_type_bytes(ty)
            + std::mem::size_of::<(rava_source::FileId, rava_source::RevisionId)>()
            + std::mem::size_of::<Vec<(String, Ty)>>()
            + fields
                .iter()
                .map(|(name, ty)| {
                    std::mem::size_of::<String>() + name.len() + editor_type_bytes(ty)
                })
                .sum::<usize>();
        if let Ok(mut cache) = self.fields.lock()
            && cache.values.len() < 256
            && cache.bytes.saturating_add(bytes) <= 4 * 1024 * 1024
            && !cache.values.contains_key(&key)
        {
            cache.bytes += bytes;
            cache.values.insert(key, fields.clone());
        }
        Some(fields)
    }

    pub(super) fn fields(
        &self,
        binding: Span,
        path: &[String],
        access: Span,
    ) -> Vec<(String, String)> {
        if path.len() > ast::MAX_DEPTH {
            return Vec::new();
        }
        let Some((_, mut ty)) = self
            .bindings
            .iter()
            .find(|(span, _)| *span == binding)
            .cloned()
        else {
            return Vec::new();
        };
        let mut resolver = None;
        for field in path {
            let Some(fields) = self.field_set(&ty, access, &mut resolver) else {
                return Vec::new();
            };
            let Some((_, next)) = fields.into_iter().find(|(name, _)| name == field) else {
                return Vec::new();
            };
            ty = next;
        }
        self.field_set(&ty, access, &mut resolver)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(name, ty)| {
                presentation::Presentation::prepare(
                    presentation::Context {
                        names: self.standard.presentation.as_deref(),
                        ..Default::default()
                    },
                    access,
                    &[&ty],
                    &[],
                )
                .and_then(|names| names.ty(&ty))
                .ok()
                .map(|text| (name, text))
            })
            .collect()
    }
}

pub(super) fn editor_field_types(
    module: &ast::Module,
    ty: &ast::Type,
    span: Span,
) -> Vec<(String, String)> {
    let Ok(checker) = Checker::new(module) else {
        return Vec::new();
    };
    let Ok(ty) = checker.resolve_type(ty, &BTreeMap::new()) else {
        return Vec::new();
    };
    checker
        // This API inspects declarations in the supplied module. `span` belongs
        // to the temporary type-spelling parser, not to a source access site.
        .fields(&ty, span)
        .unwrap_or_default()
        .into_iter()
        .map(|(name, ty, _)| (name, ty.display()))
        .collect()
}

pub(super) fn prepare_with_standard(
    mut module: ast::Module,
    standard_intrinsics: &crate::standard_intrinsics::Calls,
) -> Result<Prepared, Vec<Diagnostic>> {
    for token in &module.tokens {
        if let ast::Kind::Deferred(literal) = &token.kind
            && literal.milestone != 5
            && !matches!(literal.kind.as_str(), "json" | "html" | "markdown" | "jsx")
        {
            return Err(vec![crate::failures::unavailable(
                &literal.kind,
                "literal",
                literal.milestone,
                "E_UNAVAILABLE",
                token.span,
            )]);
        }
    }
    let standard_intrinsics = &constants::initializers(&mut module, standard_intrinsics)?;
    let elaborate = !standard_intrinsics.is_empty()
        || !standard_intrinsics.adapter_calls.is_empty()
        || !standard_intrinsics.declarations.is_empty()
        || needs_elaboration(&module);
    let mut checker = match Checker::with_standard(&module, false, None, standard_intrinsics) {
        Ok(checker) => checker,
        Err(error) => {
            let (diagnostics, _) =
                diagnostics::analyze_prepared_with_standard(&module, standard_intrinsics);
            return Err(if diagnostics.is_empty() {
                vec![error]
            } else {
                diagnostics
            });
        }
    };
    checker.standard_intrinsics = standard_intrinsics.clone();
    checker.assistance_enabled = false;
    if let Err(error) = checker.check_all() {
        let (diagnostics, _) =
            diagnostics::analyze_prepared_with_standard(&module, standard_intrinsics);
        return Err(if diagnostics.is_empty() {
            vec![error]
        } else {
            diagnostics
        });
    }
    if !checker.holes.is_empty() {
        return Err(checker.hole_diagnostics(0));
    }
    let semantic_facts = semantic::collect(&checker).map_err(|e| vec![e])?;
    // Contextual numeric typing rewrites checked literals even in otherwise
    // simple modules. Returning the original syntax would discard that typing.
    if !elaborate && !checker.contextual_numbers {
        return Ok(Prepared {
            source_concepts: Vec::new(),
            concepts: BTreeMap::new(),
            function_origins: checker
                .functions
                .iter()
                .flatten()
                .filter_map(|function| {
                    function.source_origin.clone().map(|origin| {
                        (
                            function.name.clone(),
                            source_origins::NormalizedOrigin::Source {
                                origin,
                                arguments: Vec::new(),
                            },
                        )
                    })
                })
                .collect(),
            module,
            roles: Vec::new(),
            nominals: BTreeMap::new(),
            forms: BTreeMap::new(),
            rule_public: BTreeMap::new(),
            rules: Vec::new(),
            explanations: Vec::new(),
            semantic_facts,
        });
    }
    let mut prepared = normalize::Normalizer::new(&checker)
        .run()
        .map_err(|e| vec![e])?;
    prepared.semantic_facts = semantic_facts;
    Ok(prepared)
}
fn needs_elaboration(module: &ast::Module) -> bool {
    fn ty(t: &ast::Type) -> bool {
        matches!(t, ast::Type::Applied(_) | ast::Type::Function(_))
            || matches!(t,ast::Type::Named(n) if builtin_arity(&n.name).is_some())
    }
    fn expr(e: &ast::Expr) -> bool {
        if matches!(&e.kind,ast::ExprKind::Deferred(d) if d.milestone == 5 || matches!(d.kind.as_str(), "json"|"html"|"markdown"|"jsx"))
        {
            return true;
        }
        match &e.kind{
            ast::ExprKind::Narrative(_)|ast::ExprKind::Lambda(_)|ast::ExprKind::FunctionRef{..}|ast::ExprKind::List(_)|ast::ExprKind::Pair(..)|ast::ExprKind::Propagate(_)|ast::ExprKind::Extract(_)|ast::ExprKind::CoreBlock{..}|ast::ExprKind::CoreList(_)|ast::ExprKind::Intrinsic(_)=>true,
            ast::ExprKind::Constructor(c)=>["present","absent","perfect","imperfect"].contains(&c.name.as_str())||c.name.starts_with("RangeIssue.")||c.name.starts_with("ArithmeticIssue.")||c.payload.as_ref().is_some_and(expr),
            ast::ExprKind::Record(r)=>r.fields.iter().any(|a|expr(&a.value)),ast::ExprKind::Projection(p)=>expr(&p.value),
            ast::ExprKind::Repeat(r)=>expr(&r.initial)||r.statements.iter().any(statement),
            ast::ExprKind::Match{subject,arms}=>expr(subject)||arms.iter().any(|a|matches!(a.pattern.kind,ast::PatternKind::Empty|ast::PatternKind::Cons{..}|ast::PatternKind::Pair{..})||matches!(&a.pattern.kind,ast::PatternKind::Constructor(c) if ["present","absent","perfect","imperfect",ast::REPLACED_SUCCESS].contains(&c.name.as_str()))||a.guard.as_ref().is_some_and(expr)||a.statements.iter().any(statement)),
            ast::ExprKind::Pipeline{initial,stages,result}=>expr(initial)||stages.iter().any(expr)||expr(result),
            ast::ExprKind::Unary(_,e)=>expr(e),ast::ExprKind::Binary(op,a,b)=>*op==ast::Binary::Divide||expr(a)||expr(b),
            ast::ExprKind::Call{name,arguments,..}=>name==ast::HOLE_TEXT||primitive_name(name)&&!["as number","concatenate"].contains(&name.as_str())||arguments.iter().any(|a|expr(&a.value)),
            ast::ExprKind::Conditional{condition,yes,no}=>expr(condition)||expr(yes)||expr(no),_=>false,
        }
    }
    fn statement(s: &ast::Statement) -> bool {
        match s {
            ast::Statement::Let {
                annotation, value, ..
            } => annotation.as_ref().is_some_and(ty) || expr(value),
            ast::Statement::Return(e)
            | ast::Statement::Yield(e)
            | ast::Statement::Perform(e)
            | ast::Statement::Match(e) => expr(e),
            ast::Statement::LoopExit { value, .. } => value.as_ref().is_some_and(expr),
            _ => true,
        }
    }
    module.tokens.iter().any(|t| matches!(&t.kind, ast::Kind::Word(name) if (name == "Core" || rava_core::resources::shape(name).is_some() || crate::catalog::deferred_type(name).is_some()))) || !module.constants.is_empty() || !module.rules.is_empty()
        || !module.nouns.is_empty()
        || !module.members.is_empty()
        || !module.aliases.is_empty()
        || module
            .records
            .iter()
            .any(|r| !r.generics.is_empty() || r.fields.iter().any(|f| ty(&f.ty)))
        || module.variants.iter().any(|v| {
            !v.generics.is_empty() || v.cases.iter().any(|c| c.payload.as_ref().is_some_and(ty))
        })
        || module.functions.iter().any(|f| {
            !f.generics.is_empty()
                || !f.constraints.is_empty()
                || ty(&f.result)
                || f.parameters.iter().any(|p| ty(&p.ty) || p.default.is_some())
                || f.statements.iter().any(statement)
        })
}
