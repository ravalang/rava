//! Move a checked row's original syntax and owned compiler state together.
use super::super::*;

#[derive(Clone)]
pub(in crate::elaboration) enum ModuleStorage<'a> {
    Borrowed(&'a ast::Module),
    Owned(Box<ast::Module>),
}
impl<'a> ModuleStorage<'a> {
    pub(in crate::elaboration) fn checking(&self) -> Result<&'a ast::Module, Diagnostic> {
        match self {
            Self::Borrowed(module) => Ok(module),
            Self::Owned(module) => {
                let at = module
                    .tokens
                    .first()
                    .map(|t| t.span)
                    .or_else(|| module.functions.first().map(|f| f.span));
                use rava_source::diagnostic::{Explanation, FactValue, Reason};
                let mut explanation = Explanation::new(Reason::MetadataReference);
                explanation.fact(
                    FactValue::Source {
                        name: "checked row".into(),
                        byte_offset: None,
                        byte_length: None,
                    },
                    at,
                );
                explanation.fact(FactValue::Requirement { rule: "R065".into(), detail: "Retained rows supply read-only checked bodies; source inference uses borrowed original syntax.".into() }, at);
                let mut diagnostic = Diagnostic::error(
                    "E_METADATA",
                    "This retained row has already completed source checking.",
                )
                .explained(explanation);
                if let Some(span) = at {
                    diagnostic.labels.push(rava_source::Label {
                        span,
                        message: "retained checked source".into(),
                        primary: true,
                    });
                }
                Err(diagnostic)
            }
        }
    }
}
impl std::ops::Deref for ModuleStorage<'_> {
    type Target = ast::Module;
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Borrowed(module) => module,
            Self::Owned(module) => module,
        }
    }
}

// Separating the module borrow first lets the caller move that same module into
// the retained row. Every other Checker field already owns its data or Arc edge.
pub(super) struct DetachedChecker {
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
impl Checker<'_> {
    pub(super) fn detach_module(self) -> DetachedChecker {
        let Self {
            module: _,
            source_ordinals,
            standard_intrinsics,
            assistance_enabled,
            assistance_work,
            contextual_numbers,
            analyzing,
            diagnostics,
            holes,
            globals,
            checking_constants,
            initialization,
            rules,
            checked_headers,
            imported_functions,
            imported_headers,
            narrative_type_requests,
            query_origins,
            argument_origins,
            semantic_origins,
            generic_origins,
            rigid_names,
            editor_bindings,
            editor_calls,
            incomplete_reads,
            solver,
            signatures,
            invalid_types,
            invalid_vocabulary,
            failed_globals,
            functions,
            borrowed_parameters,
            names,
            declarations,
            aliases,
            constructors,
            rigid_requirements,
            requirements,
            concepts,
            comparison_safety,
            generic_instances,
            next_rigid,
            next_binding,
            next_target,
        } = self;
        DetachedChecker {
            source_ordinals,
            standard_intrinsics,
            assistance_enabled,
            assistance_work,
            contextual_numbers,
            analyzing,
            diagnostics,
            holes,
            globals,
            checking_constants,
            initialization,
            rules,
            checked_headers,
            imported_functions,
            imported_headers,
            narrative_type_requests,
            query_origins,
            argument_origins,
            semantic_origins,
            generic_origins,
            rigid_names,
            editor_bindings,
            editor_calls,
            incomplete_reads,
            solver,
            signatures,
            invalid_types,
            invalid_vocabulary,
            failed_globals,
            functions,
            borrowed_parameters,
            names,
            declarations,
            aliases,
            constructors,
            rigid_requirements,
            requirements,
            concepts,
            comparison_safety,
            generic_instances,
            next_rigid,
            next_binding,
            next_target,
        }
    }
}
impl DetachedChecker {
    pub(super) fn attach_module(self, module: Box<ast::Module>) -> Checker<'static> {
        let Self {
            source_ordinals,
            standard_intrinsics,
            assistance_enabled,
            assistance_work,
            contextual_numbers,
            analyzing,
            diagnostics,
            holes,
            globals,
            checking_constants,
            initialization,
            rules,
            checked_headers,
            imported_functions,
            imported_headers,
            narrative_type_requests,
            query_origins,
            argument_origins,
            semantic_origins,
            generic_origins,
            rigid_names,
            editor_bindings,
            editor_calls,
            incomplete_reads,
            solver,
            signatures,
            invalid_types,
            invalid_vocabulary,
            failed_globals,
            functions,
            borrowed_parameters,
            names,
            declarations,
            aliases,
            constructors,
            rigid_requirements,
            requirements,
            concepts,
            comparison_safety,
            generic_instances,
            next_rigid,
            next_binding,
            next_target,
        } = self;
        Checker {
            module: ModuleStorage::Owned(module),
            source_ordinals,
            standard_intrinsics,
            assistance_enabled,
            assistance_work,
            contextual_numbers,
            analyzing,
            diagnostics,
            holes,
            globals,
            checking_constants,
            initialization,
            rules,
            checked_headers,
            imported_functions,
            imported_headers,
            narrative_type_requests,
            query_origins,
            argument_origins,
            semantic_origins,
            generic_origins,
            rigid_names,
            editor_bindings,
            editor_calls,
            incomplete_reads,
            solver,
            signatures,
            invalid_types,
            invalid_vocabulary,
            failed_globals,
            functions,
            borrowed_parameters,
            names,
            declarations,
            aliases,
            constructors,
            rigid_requirements,
            requirements,
            concepts,
            comparison_safety,
            generic_instances,
            next_rigid,
            next_binding,
            next_target,
        }
    }
}
