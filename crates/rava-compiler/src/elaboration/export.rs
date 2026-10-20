//! Checked declaration export. Every type comes from the checker and every key
//! comes from linker provenance; presentation spellings never establish identity.
use super::*;
use crate::metadata::admission as allocation;
mod adapters;
mod concepts;
pub(crate) use adapters::adapter_projections;
use std::cell::RefCell;
type Contracts = RefCell<(BTreeMap<InlineType, NamedTypeContract>, usize)>;
use crate::{
    metadata::*,
    standard_intrinsics::{Calls, DeclarationOrigin},
};
use rava_source::identity::{InlineParameter, InlineType, ModuleIdentity, SymbolKey, SymbolKind};

fn projection_failure(message: &str, span: Span, depth: Option<usize>) -> Diagnostic {
    use rava_source::diagnostic::{Explanation, FactValue, Reason};
    let reason = if depth.is_some() {
        Reason::MetadataLimit
    } else {
        Reason::MetadataReference
    };
    let mut explanation = Explanation::new(reason);
    explanation.fact(
        FactValue::Source {
            name: "checked declaration".into(),
            byte_offset: Some(span.range().start),
            byte_length: Some(span.range().len()),
        },
        Some(span),
    );
    if let Some(observed) = depth {
        explanation.fact(
            FactValue::Budget {
                name: "exported type depth".into(),
                maximum: Some((MAX_TYPE_DEPTH - 1) as u64),
                observed: Some(observed as u64),
            },
            Some(span),
        );
    } else {
        explanation.fact(
            FactValue::Requirement {
                rule: "Design 59".into(),
                detail: message.into(),
            },
            Some(span),
        );
    }
    Diagnostic::at("E_METADATA", "R068", message, span).explained(explanation)
}
fn failure(message: &str, span: Span) -> Diagnostic {
    projection_failure(message, span, None)
}
fn core_key(name: &str, kind: SymbolKind) -> SymbolKey {
    SymbolKey {
        module: ModuleIdentity::Core {
            catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
        },
        kind,
        name: vec![name.into()],
    }
}
fn projection_depth(depth: usize, span: Span) -> Result<(), Diagnostic> {
    if depth >= MAX_TYPE_DEPTH {
        Err(projection_failure(
            "This exported type exceeds the type-depth limit.",
            span,
            Some(depth),
        ))
    } else {
        Ok(())
    }
}
struct Projector<'a, 'm> {
    // Runtime layouts retain private record structure; exported views retain visibility.
    runtime: bool,
    checker: &'a Checker<'m>,
    calls: &'a Calls,
    view: View,
    owner: &'a SymbolKey,
    parameters: BTreeMap<usize, usize>,
    variables: BTreeMap<usize, usize>,
    span: Span,
    contracts: Option<&'a Contracts>,
    owned: Option<&'a BTreeSet<ModuleIdentity>>,
    budget: allocation::Alloc<'a>,
}
impl Projector<'_, '_> {
    fn retain(&self, ty: &Ty, form: InlineType) -> Result<InlineType, Diagnostic> {
        if let Some(contracts) = self.contracts
            && let InlineType::Named { opaque, .. } = &form
        {
            let mut facts = contracts.borrow_mut();
            if !facts.0.contains_key(&form) {
                if facts.0.len() >= MAX_MATERIALIZED_TYPE_NODES {
                    return Err(failure(
                        "The checked metadata exceeds its named-type limit.",
                        self.span,
                    ));
                }
                let resolved = self.checker.solver.resolve_checked(ty, self.span)?;
                fn parameters(ty: &Ty) -> usize {
                    match ty {
                        Ty::Var(_) | Ty::Rigid { .. } => 1,
                        Ty::Named(_, args) => args
                            .iter()
                            .map(parameters)
                            .fold(0usize, usize::saturating_add),
                        Ty::Function(args, result, _) => args
                            .iter()
                            .map(|(_, ty)| parameters(ty))
                            .fold(parameters(result), usize::saturating_add),
                        _ => 0,
                    }
                }
                let arguments = parameters(&resolved);
                // Each of five guarantees has at most five requirements per owning argument.
                allocation::reserve(
                    self.budget,
                    768 + 192
                        + std::mem::size_of::<NamedTypeContract>()
                        + arguments.saturating_mul(50 * std::mem::size_of::<ArgumentRequirement>()),
                )?;
                let key = self.copy(&form)?;
                let contract = concepts::contract(self, &resolved, *opaque, &mut facts.1)?;
                facts.0.insert(key, contract);
            }
        }
        Ok(form)
    }
    fn text(&self, value: &str) -> Result<String, Diagnostic> {
        allocation::text(self.budget, value)
    }
    fn copy<T: crate::metadata::TypedMetadata>(&self, value: &T) -> Result<T, Diagnostic> {
        allocation::copy(self.budget, value)
    }
    fn core_key(&self, name: &str, kind: SymbolKind) -> Result<SymbolKey, Diagnostic> {
        let mut names = allocation::vector(self.budget, 1)?;
        names.push(self.text(name)?);
        Ok(SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: self.text(rava_stdlib::CORE_CATALOG_DIGEST)?,
            },
            kind,
            name: names,
        })
    }
    fn ty(&self, ty: &Ty) -> Result<InlineType, Diagnostic> {
        self.convert(ty, 0)
    }
    fn convert(&self, ty: &Ty, depth: usize) -> Result<InlineType, Diagnostic> {
        projection_depth(depth, self.span)?;
        let child = |ty| self.convert(ty, depth + 1);
        let scalar = match ty {
            Ty::Int => Some("Int"),
            Ty::Number => Some("Number"),
            Ty::String => Some("String"),
            Ty::Bool => Some("Bool"),
            Ty::Unit => Some("Unit"),
            Ty::Never => Some("Never"),
            _ => None,
        };
        if let Some(name) = scalar {
            return self.retain(
                ty,
                InlineType::Named {
                    declaration: self.core_key(name, SymbolKind::Builtin)?,
                    arguments: vec![],
                    opaque: false,
                },
            );
        }
        let form = match ty {
            Ty::Rigid { id, .. } => InlineType::Parameter {
                owner: self.copy(self.owner)?,
                ordinal: *self.parameters.get(id).ok_or_else(|| {
                    failure("A generic type has no declaration owner.", self.span)
                })?,
            },
            Ty::Var(id) => {
                if let Some(ordinal) = self.variables.get(id) {
                    InlineType::Parameter {
                        owner: self.copy(self.owner)?,
                        ordinal: *ordinal,
                    }
                } else {
                    let resolved = self.checker.solver.resolve_checked(ty, self.span)?;
                    if matches!(resolved, Ty::Var(_)) {
                        return Err(failure(
                            "This declaration still has an unresolved type.",
                            self.span,
                        ));
                    }
                    return child(&resolved);
                }
            }
            Ty::Function(parameters, result, effects) => InlineType::Function {
                parameters: allocation::collect(
                    self.budget,
                    parameters.len(),
                    parameters.iter().map(|(label, ty)| {
                        Ok(InlineParameter {
                            label: self.text(label)?,
                            ty: child(ty)?,
                        })
                    }),
                )?,
                result: allocation::boxed(self.budget, child(result)?)?,
                effects: bounded_effects(*effects, self.budget)?,
            },
            Ty::Named(name, args) => {
                if let Some(rule_name) = name.strip_prefix("$Validated:") {
                    let fingerprint = self
                        .checker
                        .rules
                        .get(rule_name)
                        .map(|rule| rule.fingerprint.as_str())
                        .or_else(|| {
                            self.checker
                                .imported_headers
                                .rule(rule_name)
                                .map(|rule| rule.fingerprint.as_str())
                        })
                        .ok_or_else(|| {
                            failure("The checked rule identity is unavailable.", self.span)
                        })?;
                    let _lookup = allocation::Scratch::new(self.budget, rule_name.len())?;
                    let key = self
                        .calls
                        .symbols
                        .get(&(SymbolKind::Rule, rule_name.into()))
                        .ok_or_else(|| failure("The rule has no source identity.", self.span))?;
                    let key = self.copy(&key.key)?;
                    InlineType::Validated {
                        value: allocation::boxed(self.budget, child(&args[0])?)?,
                        rule: key,
                        fingerprint: self.text(fingerprint)?,
                    }
                } else if let Some(carrier) = crate::standard_intrinsics::carrier_of(name) {
                    let origin = self.calls.declarations.get(name).ok_or_else(|| {
                        failure(
                            "A bundled carrier has no admitted Standard origin.",
                            self.span,
                        )
                    })?;
                    let mut key = self.copy(&origin.key)?;
                    key.kind = SymbolKind::Alias;
                    key.name = allocation::collect(self.budget, 1, [self.text(carrier.alias)])?;
                    InlineType::Named {
                        declaration: key,
                        arguments: vec![],
                        opaque: true,
                    }
                } else {
                    let (declaration, opaque) = if let Some(origin) =
                        self.calls.declarations.get(name)
                    {
                        (
                            self.copy(&origin.key)?,
                            if self.runtime {
                                false
                            } else if self.contracts.is_some() || self.owned.is_some() {
                                !self
                                    .owned
                                    .is_some_and(|owners| owners.contains(&origin.key.module))
                                    && (!origin.public
                                        || self.checker.checked_concept(name).is_some_and(|c| {
                                            c.representation
                                                == super::concepts::Representation::Closed
                                        }))
                            } else {
                                !origin.public
                                    && (self.view == View::Public
                                        || matches!(
                                            origin.key.module,
                                            ModuleIdentity::Standard { .. }
                                        ))
                            },
                        )
                    } else {
                        if builtin_arity(name).is_none() {
                            return Err(failure(
                                "A named type has no checked declaration identity.",
                                self.span,
                            ));
                        }
                        (
                            self.core_key(name, core_kind(name))?,
                            narrative::private_carrier(ty)
                                || rava_core::resources::shape(name)
                                    .is_some_and(|s| s.kind == "opaque"),
                        )
                    };
                    InlineType::Named {
                        declaration,
                        arguments: allocation::collect(
                            self.budget,
                            args.len(),
                            args.iter().map(child),
                        )?,
                        opaque,
                    }
                }
            }
            _ => unreachable!("primitive types handled above"),
        };
        self.retain(ty, form)
    }
}
fn bounded_effects(effects: u16, budget: allocation::Alloc<'_>) -> Result<Vec<String>, Diagnostic> {
    // The fixed effect vocabulary is shared with ordinary signature rendering.
    let _scratch = allocation::Scratch::new(budget, 16 * (std::mem::size_of::<String>() + 32))?;
    let values = sorted_effects(effects);
    allocation::collect(
        budget,
        values.len(),
        values.iter().map(|s| allocation::text(budget, s)),
    )
}

fn sorted_effects(effects: u16) -> Vec<String> {
    let mut v = effect_strings(effects);
    v.sort();
    v
}

/// Current concrete value guarantees use the same identity and visibility
/// projection as declaration metadata. Unresolved generic owners are omitted.
pub(super) fn editor_contract(
    checker: &Checker<'_>,
    ty: &Ty,
    access: Span,
    known: &BTreeMap<InlineType, NamedTypeContract>,
) -> Option<NamedTypeContract> {
    let Ty::Named(name, _) = ty else {
        return None;
    };
    let calls = &checker.standard_intrinsics;
    let owner = &calls.declarations.get(name)?.key;
    let accessing = calls
        .source_ownership()
        .ok()??
        .owner(access.file(), access.revision())?;
    let owned = BTreeSet::from([accessing.clone()]);
    let projector = Projector {
        runtime: false,
        checker,
        calls,
        view: View::Local,
        owner,
        parameters: BTreeMap::new(),
        variables: BTreeMap::new(),
        span: access,
        contracts: None,
        owned: Some(&owned),
        budget: None,
    };
    let form = projector.ty(ty).ok()?;
    let InlineType::Named { opaque, .. } = &form else {
        return None;
    };
    // A package-local export may show a mixed-private record completely. Reuse
    // its visibility only for the owner or for an already opaque public view.
    if (accessing == &owner.module || *opaque)
        && let Some(contract) = known.get(&form)
    {
        return Some(contract.clone());
    }
    concepts::contract(&projector, ty, *opaque, &mut 0).ok()
}
/// Original selected-key result expressed in the nominal declaration's generic order.
pub(super) fn concept_result(
    checker: &Checker<'_>,
    ty: &Ty,
    owner: &SymbolKey,
    parameters: &[usize],
    span: Span,
) -> Result<InlineType, Diagnostic> {
    let form = Projector {
        runtime: false,
        checker,
        calls: &checker.standard_intrinsics,
        view: View::Local,
        owner,
        parameters: parameters
            .iter()
            .copied()
            .enumerate()
            .map(|(ordinal, id)| (id, ordinal))
            .collect(),
        variables: BTreeMap::new(),
        span,
        contracts: None,
        owned: None,
        budget: None,
    }
    .ty(ty)?;
    form.encoded_len(65_536).map_err(|_| {
        failure(
            "The selected key result exceeds the type metadata budget.",
            span,
        )
    })?;
    Ok(form)
}

/// Project one checked row type with its complete live allocation allowance.
pub(super) fn concept_result_admitted(
    checker: &Checker<'_>,
    ty: &Ty,
    owner: &SymbolKey,
    parameters: &[usize],
    span: Span,
    budget: &mut crate::package::interface::admission::Budget,
) -> Result<InlineType, Diagnostic> {
    use allocation::Allocation;
    let ledger = RefCell::new(budget);
    let allocation = Some(&ledger as &dyn Allocation);
    // A root B-tree and the sparsest legal per-entry internal-node share.
    let _parameters = allocation::Scratch::new(
        allocation,
        768usize.saturating_add(parameters.len().saturating_mul(192)),
    )?;
    let mut parameter_index = BTreeMap::new();
    for (ordinal, id) in parameters.iter().copied().enumerate() {
        if parameter_index.insert(id, ordinal).is_some() {
            return Err(failure(
                "A checked generic ordinal must have one original owner.",
                span,
            ));
        }
    }
    // resolution_cost includes every type/label header and each eight bytes of
    // text. Four shares cover Result<Vec> minimum-four capacity and overlapping
    // geometric growth while the existing solver constructs the resolved tree.
    let cost = checker
        .solver
        .resolution_cost(ty, ledger.remaining() / 32)
        .ok_or_else(|| ledger.failure())?;
    let mut resolved_allowance = allocation::Scratch::new(allocation, cost.saturating_mul(32))?;
    let resolved = checker.solver.resolve_checked(ty, span)?;
    let actual = resolved_storage(&resolved);
    resolved_allowance.grow(actual.saturating_sub(cost.saturating_mul(32)))?;
    let projector = Projector {
        runtime: false,
        checker,
        calls: &checker.standard_intrinsics,
        view: View::Local,
        owner,
        parameters: parameter_index,
        variables: BTreeMap::new(),
        span,
        contracts: None,
        owned: None,
        budget: allocation,
    };
    let form = projector.ty(&resolved)?;
    form.encoded_len(65_536).map_err(|error| match error {
        rava_source::identity::IdentityError::Limit => crate::package::diagnostics::limit(
            "checked-row canonical type bytes",
            65_536,
            65_537,
            Some(span),
        ),
        _ => failure(
            "The checked type must retain its valid canonical declaration identities.",
            span,
        ),
    })?;
    drop(projector);
    drop(resolved);
    Ok(form)
}
// The solver already checked depth and node limits before this allocation-free
// capacity pass. Rigid names share their existing checked Arc allocation.
fn resolved_storage(ty: &Ty) -> usize {
    match ty {
        Ty::Named(name, arguments) => name
            .capacity()
            .saturating_add(
                arguments
                    .capacity()
                    .saturating_mul(std::mem::size_of::<Ty>()),
            )
            .saturating_add(
                arguments
                    .iter()
                    .map(resolved_storage)
                    .fold(0usize, usize::saturating_add),
            ),
        Ty::Function(arguments, result, _) => arguments
            .capacity()
            .saturating_mul(std::mem::size_of::<(String, Ty)>())
            .saturating_add(
                arguments
                    .iter()
                    .map(|(label, ty)| label.capacity().saturating_add(resolved_storage(ty)))
                    .fold(0usize, usize::saturating_add),
            )
            .saturating_add(std::mem::size_of::<Ty>())
            .saturating_add(resolved_storage(result)),
        Ty::Rigid { .. }
        | Ty::Var(_)
        | Ty::Int
        | Ty::Number
        | Ty::String
        | Ty::Bool
        | Ty::Unit
        | Ty::Never => 0,
    }
}

/// Preserve the checked concrete form for runtime evidence without publishing
/// a metadata export. Generic variables must already have been instantiated.
pub(super) fn runtime_type(
    checker: &Checker<'_>,
    ty: &Ty,
    span: Span,
) -> Result<InlineType, Diagnostic> {
    let owner = core_key("Unit", SymbolKind::Builtin);
    let form = Projector {
        runtime: true,
        checker,
        calls: &checker.standard_intrinsics,
        view: View::Local,
        owner: &owner,
        parameters: BTreeMap::new(),
        variables: BTreeMap::new(),
        span,
        contracts: None,
        owned: None,
        budget: None,
    }
    .ty(ty)?;
    form.encoded_len(65_536).map_err(|_| {
        failure(
            "This checked type exceeds the runtime type-form limit.",
            span,
        )
    })?;
    Ok(form)
}
/// Complete stored safety expressed against this nominal type's arguments.
#[allow(dead_code)] // Consumed by the separately integrated internal-interface projection.
pub(super) fn concept_safety(
    checker: &Checker<'_>,
    ty: &Ty,
    span: Span,
) -> Result<SafetyContract, Diagnostic> {
    concepts::safety(checker, ty, span, &mut 0)
}
fn row(
    origin: &DeclarationOrigin,
    span: Option<Span>,
    ty: InlineType,
    budget: allocation::Alloc<'_>,
) -> Result<CheckedDeclaration, Diagnostic> {
    Ok(owned_row(
        allocation::copy(budget, &origin.key)?,
        origin.public,
        span,
        ty,
    ))
}
fn owned_row(
    key: SymbolKey,
    public: bool,
    span: Option<Span>,
    ty: InlineType,
) -> CheckedDeclaration {
    CheckedDeclaration {
        key,
        visibility: if public {
            Visibility::Public
        } else {
            Visibility::Private
        },
        declaration: span,
        attachment: span,
        top_level: true,
        ty,
        layout: None,
        availability: Availability::Available,
        availability_reason: None,
        signature: None,
        test: None,
    }
}
fn attachment(source: &MetadataSource, span: Span) -> Span {
    let start = span.range().start;
    let line = source.snapshot.text()[..start]
        .rfind(['\n', '\r'])
        .map_or(0, |p| p + 1);
    let prefix = &source.snapshot.text()[line..start];
    if prefix.trim().is_empty()
        || matches!(
            prefix.trim(),
            "public"
                | "public type"
                | "type"
                | "public let"
                | "let"
                | "public alias"
                | "alias"
                | "def"
                | "public def"
        )
    {
        source.snapshot.span(line..span.range().end).unwrap_or(span)
    } else {
        span
    }
}
fn origin<'a>(
    calls: &'a Calls,
    kind: SymbolKind,
    name: &str,
    span: Span,
) -> Result<&'a DeclarationOrigin, Diagnostic> {
    calls
        .symbols
        .get(&(kind, name.into()))
        .or_else(|| calls.declarations.get(name).filter(|o| o.key.kind == kind))
        .ok_or_else(|| failure("This declaration has no linker-owned identity.", span))
}
fn signature(
    p: &Projector<'_, '_>,
    s: &Signature,
    bindings: &[ast::Parameter],
) -> Result<CheckedSignature, Diagnostic> {
    let mut generics = allocation::vector(p.budget, s.rigids.len())?;
    for (ordinal, id) in s.rigids.iter().enumerate() {
        let count = s
            .constraints
            .iter()
            .filter(|(t, r)| {
                matches!(t, Ty::Rigid {id: rid,..} if rid == id)
                    && matches!(r, Requirement::Equality | Requirement::Order)
            })
            .count();
        let mut constraints = allocation::vector(p.budget, count)?;
        for (t, r) in &s.constraints {
            if !matches!(t, Ty::Rigid {id: rid,..} if rid == id) {
                continue;
            }
            if let Some(name) = match r {
                Requirement::Equality => Some("equality"),
                Requirement::Order => Some("order"),
                _ => None,
            } {
                constraints.push(p.text(name)?);
            }
        }
        constraints.sort_unstable();
        constraints.dedup();
        generics.push(CheckedGeneric {
            name: p.text(&s.generic_names[ordinal])?,
            ty: InlineType::Parameter {
                owner: p.copy(p.owner)?,
                ordinal,
            },
            constraints,
        });
    }
    let parameters = allocation::collect(
        p.budget,
        s.parameters.len(),
        s.parameters.iter().enumerate().map(|(i, (label, ty))| {
            Ok(CheckedParameter {
                label: p.text(label)?,
                binding: p.text(bindings.get(i).map_or(label.as_str(), |v| v.name.as_str()))?,
                ty: p.ty(ty)?,
            })
        }),
    )?;
    Ok(CheckedSignature {
        generics,
        parameters,
        result: p.ty(&s.result)?,
        effects: bounded_effects(s.effects, p.budget)?,
    })
}
fn signature_type(
    p: &Projector<'_, '_>,
    signature: &CheckedSignature,
) -> Result<InlineType, Diagnostic> {
    Ok(InlineType::Function {
        parameters: allocation::collect(
            p.budget,
            signature.parameters.len(),
            signature.parameters.iter().map(|v| {
                Ok(InlineParameter {
                    label: p.text(&v.label)?,
                    ty: p.copy(&v.ty)?,
                })
            }),
        )?,
        result: allocation::boxed(p.budget, p.copy(&signature.result)?)?,
        effects: allocation::collect(
            p.budget,
            signature.effects.len(),
            signature.effects.iter().map(|v| p.text(v)),
        )?,
    })
}

fn test_failure(message: &str, span: Span) -> Diagnostic {
    use rava_source::diagnostic::{Explanation, FactValue, Reason};
    let mut explanation = Explanation::new(Reason::TestEntry);
    explanation.fact(
        FactValue::Requirement {
            rule: "Design 59".into(),
            detail: message.into(),
        },
        Some(span),
    );
    Diagnostic::at("E_TEST", "Design 59", message, span).explained(explanation)
}
fn test(p: &Projector<'_, '_>, s: &Signature) -> Result<CheckedTest, Diagnostic> {
    if !s.rigids.is_empty() {
        return Err(test_failure(
            "A test must have a concrete signature without generic parameters.",
            p.span,
        ));
    }
    if ownership::affine(p.checker, &s.result, p.span)? {
        return Err(test_failure(
            "A test result cannot retain an affine resource.",
            p.span,
        ));
    }
    let result = match &s.result {
        Ty::Bool => TestResult::Bool,
        Ty::Named(name, args) if name == "Assessment" && args.len() == 1 => TestResult::Assessment,
        Ty::Named(name, args) if name == "Outcome" && args.len() == 2 => {
            match (&args[0], &args[1]) {
                (Ty::Named(validated, values), Ty::Named(violation, subjects))
                    if validated.starts_with("$Validated:")
                        && violation == "RuleViolation"
                        && values == subjects =>
                {
                    TestResult::Rule
                }
                _ => {
                    return Err(test_failure(
                        "A test must return Bool, a rule Outcome, or Assessment.",
                        p.span,
                    ));
                }
            }
        }
        _ => {
            return Err(test_failure(
                "A test must return Bool, a rule Outcome, or Assessment.",
                p.span,
            ));
        }
    };
    let parameters=allocation::collect(p.budget, s.parameters.len(), s.parameters.iter().map(|(label,ty)|{
        // Launch capabilities, as entry parameters admit them: the Core grants
        // and bundled grant carriers such as Rava.Environment's grant.
        let launch = |name: &str| {
            rava_core::entry::GRANTS.contains(&name)
                || crate::standard_intrinsics::carrier_of(name).is_some_and(|carrier| {
                    rava_source::extensions::grant_kind(carrier.public).is_some()
                })
        };
        if !matches!(ty,Ty::Named(name,args) if args.is_empty() && launch(name)) {
            return Err(test_failure("Test parameters must be launch capabilities; application arguments are not test inputs.",p.span));
        }
        Ok(CheckedTestParameter {label:p.text(label)?,capability_type:p.ty(ty)?})
    }))?;
    Ok(CheckedTest {
        result,
        parameters,
        effects: bounded_effects(s.effects, p.budget)?,
    })
}

pub(crate) fn checked_example_with_budget(
    mut module: ast::Module,
    calls: &Calls,
    entry: &SymbolKey,
    budget: &mut crate::package::interface::admission::Budget,
) -> Result<Result<CheckedTest, Diagnostic>, Vec<Diagnostic>> {
    let calls = &constants::initializers(&mut module, calls)?;
    let mut checker = Checker::with_standard(&module, false, None, calls).map_err(|e| vec![e])?;
    checker.assistance_enabled = false;
    checker.check_all().map_err(|e| vec![e])?;
    if !checker.holes.is_empty() {
        return Err(checker.hole_diagnostics(0));
    }
    let (index, function) = checker
        .module
        .functions
        .iter()
        .enumerate()
        .find(|(_, function)| {
            calls
                .symbols
                .get(&(SymbolKind::Function, function.name.clone()))
                .is_some_and(|origin| &origin.key == entry)
        })
        .ok_or_else(|| {
            vec![failure(
                "The checked example entry is unavailable.",
                budget.span(),
            )]
        })?;
    let signature = checker.checked_signature(index).map_err(|e| vec![e])?;
    budget.synchronize_presentation().map_err(|e| vec![e])?;
    let allocation = RefCell::new(budget);
    let diagnostic = allocation::Scratch::new(Some(&allocation), 4096).map_err(|e| vec![e])?;
    let projector = Projector {
        runtime: false,
        checker: &checker,
        calls,
        view: View::Local,
        owner: entry,
        parameters: BTreeMap::new(),
        variables: BTreeMap::new(),
        span: function.span,
        contracts: None,
        owned: None,
        budget: Some(&allocation),
    };
    let result = test(&projector, signature);
    if result.as_ref().is_err_and(|e| e.code == "E_LIMIT") {
        return Err(vec![result.unwrap_err()]);
    }
    if result.is_err() {
        diagnostic.retain();
    }
    Ok(result)
}

pub(crate) fn checked(
    mut module: ast::Module,
    calls: &Calls,
    sources: &[MetadataSource],
    view: View,
) -> Result<CheckedExport, Vec<Diagnostic>> {
    let calls = &constants::initializers(&mut module, calls)?;
    let mut checker = Checker::with_standard(&module, false, None, calls).map_err(|e| vec![e])?;
    checker.assistance_enabled = false;
    checker.check_all().map_err(|e| vec![e])?;
    if !checker.holes.is_empty() {
        return Err(checker.hole_diagnostics(0));
    }
    extract(&checker, calls, sources, view, None).map_err(|e| vec![e])
}
pub(crate) fn checked_with_budget(
    mut module: ast::Module,
    calls: &Calls,
    sources: &[MetadataSource],
    view: View,
    budget: &mut crate::package::interface::admission::Budget,
) -> Result<CheckedExport, Vec<Diagnostic>> {
    let calls = &constants::initializers(&mut module, calls)?;
    let mut checker = Checker::with_standard(&module, false, None, calls).map_err(|e| vec![e])?;
    checker.assistance_enabled = false;
    checker.check_all().map_err(|e| vec![e])?;
    if !checker.holes.is_empty() {
        return Err(checker.hole_diagnostics(0));
    }
    budget.synchronize_presentation().map_err(|e| vec![e])?;
    extract(&checker, calls, sources, view, Some(&RefCell::new(budget))).map_err(|e| vec![e])
}
fn extract(
    checker: &Checker<'_>,
    calls: &Calls,
    sources: &[MetadataSource],
    view: View,
    budget: allocation::Alloc<'_>,
) -> Result<CheckedExport, Diagnostic> {
    let mut rows = Vec::new();
    let contracts = Contracts::default();
    let owned_bytes = sources.iter().try_fold(768usize, |total, source| {
        crate::package::interface::admission::measure(&source.module, usize::MAX)
            .map(|m| total.saturating_add(m.storage + 192))
            .map_err(|_| {
                failure(
                    "A source owner cannot be measured.",
                    source.snapshot.span(0..0).unwrap(),
                )
            })
    })?;
    let _owned_storage = allocation::Scratch::new(budget, owned_bytes)?;
    let owned: BTreeSet<_> = sources
        .iter()
        .filter(|s| view == View::Local && s.selected)
        .map(|s| s.module.clone())
        .collect();
    let projector = |owner, span| Projector {
        runtime: false,
        checker,
        calls,
        view,
        owner,
        parameters: BTreeMap::new(),
        variables: BTreeMap::new(),
        span,
        contracts: Some(&contracts),
        owned: Some(&owned),
        budget,
    };
    for (index, f) in checker.module.functions.iter().enumerate() {
        let Some(o) = calls.symbols.get(&(SymbolKind::Function, f.name.clone())) else {
            continue;
        };
        let s = checker.checked_signature(index)?;
        let mut p = projector(&o.key, f.span);
        let _parameters = allocation::Scratch::new(
            budget,
            768 + s
                .rigids
                .len()
                .saturating_mul(192 + 2 * std::mem::size_of::<usize>()),
        )?;
        p.parameters = s
            .rigids
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, i))
            .collect();
        let sig = signature(&p, s, &f.parameters)?;
        let function_type = signature_type(&p, &sig)?;
        let mut r = row(o, Some(f.span), function_type, budget)?;
        r.signature = Some(sig);
        let diagnostic_storage = allocation::Scratch::new(budget, 4096)?;
        let result = test(&p, s);
        if let Err(error) = &result
            && error.code != "E_TEST"
            && budget.is_some()
        {
            return Err(error.clone());
        }
        if result.is_err() {
            diagnostic_storage.retain();
        } else {
            drop(diagnostic_storage);
        }
        r.test = Some(result);
        allocation::push(budget, &mut rows, r)?;
    }
    for (name, d) in &checker.declarations {
        let kind = match d {
            Declaration::Record(_) => SymbolKind::Record,
            Declaration::Variant(_) => SymbolKind::Variant,
        };
        let o = origin(calls, kind, name, d.span())?;
        let mut p = projector(&o.key, d.span());
        let _parameter_storage = allocation::Scratch::new(
            budget,
            1536 + d
                .generics()
                .iter()
                .map(|g| 384 + 4 * std::mem::size_of::<Ty>() + 4 * g.name.len())
                .sum::<usize>(),
        )?;
        let parameters = d
            .generics()
            .iter()
            .enumerate()
            .map(|(i, g)| {
                p.parameters.insert(i, i);
                (g.name.clone(), Ty::rigid(i, g.name.as_str()))
            })
            .collect::<BTreeMap<_, _>>();
        // Declaration order determines generic arguments, independently of names.
        let args = d
            .generics()
            .iter()
            .map(|g| parameters[&g.name].clone())
            .collect();
        let ty = Ty::named(name, args);
        let mut r = row(o, Some(d.span()), p.ty(&ty)?, budget)?;
        let concept = checker
            .concepts
            .get(name)
            .ok_or_else(|| failure("This source type has no checked concept.", d.span()))?;
        let own = owned.contains(&o.key.module);
        let field_access = |field: &str| match &concept.members {
            super::concepts::CheckedMembers::Record(fields) => fields
                .iter()
                .find(|f| f.name == field)
                .map(|f| {
                    if f.access == super::concepts::MemberAccess::Owner {
                        FieldAccess::Owner
                    } else {
                        FieldAccess::Public
                    }
                })
                .expect("checked record field"),
            _ => unreachable!("record members"),
        };
        if !matches!(r.ty, InlineType::Named { opaque: true, .. }) && (o.public || own) {
            r.layout = Some(match d {
                Declaration::Record(d) => CheckedLayout::Record {
                    fields: allocation::collect(
                        budget,
                        d.fields.len(),
                        d.fields
                            .iter()
                            .filter(|f| own || field_access(&f.name) == FieldAccess::Public)
                            .map(|f| {
                                Ok(CheckedField {
                                    name: p.text(&f.name)?,
                                    ty: p.ty(&checker.resolve_type(&f.ty, &parameters)?)?,
                                    access: field_access(&f.name),
                                })
                            }),
                    )?,
                },
                Declaration::Variant(d) => CheckedLayout::Variant {
                    cases: allocation::collect(
                        budget,
                        d.cases.len(),
                        d.cases.iter().map(|c| {
                            Ok(CheckedCase {
                                name: p.text(&c.name)?,
                                payload: c
                                    .payload
                                    .as_ref()
                                    .map(|t| {
                                        checker.resolve_type(t, &parameters).and_then(|t| p.ty(&t))
                                    })
                                    .transpose()?,
                            })
                        }),
                    )?,
                },
            });
            match d {
                Declaration::Record(d) => {
                    for f in &d.fields {
                        if !own && field_access(&f.name) == FieldAccess::Owner {
                            continue;
                        }
                        let mut nested = DeclarationOrigin {
                            key: p.copy(&o.key)?,
                            public: o.public,
                        };
                        nested.public &= field_access(&f.name) == FieldAccess::Public;
                        nested.key.kind = SymbolKind::Field;
                        allocation::push(budget, &mut nested.key.name, p.text(&f.name)?)?;
                        let mut nr = owned_row(
                            nested.key,
                            nested.public,
                            Some(f.span),
                            p.ty(&checker.resolve_type(&f.ty, &parameters)?)?,
                        );
                        nr.top_level = false;
                        nr.attachment = None;
                        allocation::push(budget, &mut rows, nr)?;
                    }
                }
                Declaration::Variant(d) => {
                    for c in &d.cases {
                        let mut nested = DeclarationOrigin {
                            key: p.copy(&o.key)?,
                            public: o.public,
                        };
                        nested.key.kind = SymbolKind::Case;
                        allocation::push(budget, &mut nested.key.name, p.text(&c.name)?)?;
                        let mut nr = owned_row(nested.key, nested.public, Some(c.span), p.ty(&ty)?);
                        nr.top_level = false;
                        nr.attachment = None;
                        allocation::push(budget, &mut rows, nr)?;
                    }
                }
            }
        }
        allocation::push(budget, &mut rows, r)?;
    }
    for (name, a) in &checker.aliases {
        let o = origin(calls, SymbolKind::Alias, name, a.name_span)?;
        let p = projector(&o.key, a.name_span);
        allocation::push(
            budget,
            &mut rows,
            row(
                o,
                Some(a.name_span),
                p.ty(&checker.resolve_type(&a.target, &BTreeMap::new())?)?,
                budget,
            )?,
        )?;
    }
    for (name, b) in &checker.globals {
        let o = origin(calls, SymbolKind::Constant, name, b.span)?;
        let p = projector(&o.key, b.span);
        allocation::push(
            budget,
            &mut rows,
            row(
                o,
                Some(b.span),
                p.ty(&checker.solver.resolve_checked(&b.ty, b.span)?)?,
                budget,
            )?,
        )?;
    }
    for (name, r) in &checker.rules {
        let o = origin(calls, SymbolKind::Rule, name, r.declaration.span)?;
        let p = projector(&o.key, r.declaration.span);
        allocation::push(
            budget,
            &mut rows,
            row(
                o,
                Some(r.declaration.span),
                InlineType::Function {
                    parameters: allocation::collect(
                        budget,
                        1,
                        [Ok(InlineParameter {
                            label: p.text("it")?,
                            ty: p.ty(&r.subject)?,
                        })],
                    )?,
                    result: allocation::boxed(budget, p.ty(&Ty::Bool)?)?,
                    effects: vec![],
                },
                budget,
            )?,
        )?;
    }
    for (kind, name, span, ty) in checker
        .module
        .nouns
        .iter()
        .map(|n| (SymbolKind::Noun, &n.name, n.span, &n.ty))
        .chain(
            checker
                .module
                .members
                .iter()
                .map(|n| (SymbolKind::Members, &n.name, n.span, &n.ty)),
        )
    {
        let source = sources
            .iter()
            .find(|s| s.snapshot.file() == span.file())
            .ok_or_else(|| failure("Vocabulary source is unavailable.", span))?;
        let o = calls
            .symbols
            .values()
            .find(|o| {
                o.key.kind == kind
                    && o.key.module == source.module
                    && o.key.name.as_slice() == std::slice::from_ref(name)
            })
            .ok_or_else(|| failure("Vocabulary identity is unavailable.", span))?;
        let p = projector(&o.key, span);
        allocation::push(
            budget,
            &mut rows,
            row(
                o,
                Some(span),
                p.ty(&checker.resolve_type(ty, &BTreeMap::new())?)?,
                budget,
            )?,
        )?;
    }
    for r in &mut rows {
        if let Some(span) = r.attachment
            && let Some(source) = sources.iter().find(|s| s.snapshot.file() == span.file())
        {
            r.attachment = Some(attachment(source, span));
        }
    }
    core_operations(checker, calls, view, &owned, &contracts, &mut rows, budget)?;
    core_types(checker, calls, view, &owned, &contracts, &mut rows, budget)?;
    let mut key_associations = Vec::new();
    let mut requires_schema3 = false;
    for concept in checker.concepts.values() {
        requires_schema3 |= concept.representation == super::concepts::Representation::Closed
            || matches!(&concept.members, super::concepts::CheckedMembers::Record(fields) if fields.iter().any(|f| f.access == super::concepts::MemberAccess::Owner));
        if owned.contains(&concept.declaration.module)
            && let super::concepts::CheckedComparison::Selected(selection) = &concept.comparison
        {
            let mut substitution = allocation::vector(budget, selection.generic_to_owner.len())?;
            substitution.resize(selection.generic_to_owner.len(), 0);
            for (function, owner) in selection.generic_to_owner.iter().enumerate() {
                substitution[*owner] = function;
            }
            allocation::push(
                budget,
                &mut key_associations,
                CheckedKeyAssociation {
                    declaration: allocation::copy(budget, &concept.declaration)?,
                    function: allocation::copy(budget, &selection.function)?,
                    association_span: selection.clause_span,
                    target_span: selection.target_span,
                    key_span: selection.key_span,
                    substitution,
                },
            )?;
        }
    }
    key_associations.sort_unstable_by(|a, b| a.declaration.cmp(&b.declaration));
    Ok(CheckedExport {
        declarations: rows,
        named_contracts: contracts.into_inner().0,
        requires_schema3,
        key_associations,
    })
}
fn core_operations(
    checker: &Checker<'_>,
    calls: &Calls,
    view: View,
    owned: &BTreeSet<ModuleIdentity>,
    contracts: &Contracts,
    rows: &mut Vec<CheckedDeclaration>,
    budget: allocation::Alloc<'_>,
) -> Result<(), Diagnostic> {
    let span = checker
        .module
        .tokens
        .first()
        .map(|t| t.span)
        .expect("checked module tokens");
    // A primitive's signature only adds type variables and requirements, so one copy of the
    // checker serves every primitive once both are returned to their length before it.
    let mut c = checker.clone();
    let variables_before = c.solver.variable_count();
    let start = c.requirements.len();
    for op in crate::catalog::PRIMITIVES {
        c.solver.forget_variables_from(variables_before);
        c.requirements.truncate(start);
        let sig = c.primitive_signature(op.name, span)?;
        fn variable_slots(ty: &Ty) -> usize {
            match ty {
                Ty::Var(_) => 1,
                Ty::Named(_, args) => args.iter().map(variable_slots).sum(),
                Ty::Function(args, result, _) => {
                    args.iter().map(|(_, t)| variable_slots(t)).sum::<usize>()
                        + variable_slots(result)
                }
                _ => 0,
            }
        }
        let slots = sig
            .parameters
            .iter()
            .map(|(_, ty)| variable_slots(ty))
            .sum::<usize>()
            + variable_slots(&sig.result);
        let _identity_scratch = allocation::Scratch::new(
            budget,
            2 * (768 + slots * (192 + 2 * std::mem::size_of::<usize>())) + 128 + 2 * op.name.len(),
        )?;
        let key = core_key(op.name, SymbolKind::Function);
        let mut variables = BTreeMap::new();
        fn visit(t: &Ty, vars: &mut BTreeMap<usize, usize>) {
            match t {
                Ty::Var(id) => {
                    let next = vars.len();
                    vars.entry(*id).or_insert(next);
                }
                Ty::Named(_, args) => {
                    for a in args {
                        visit(a, vars)
                    }
                }
                Ty::Function(args, result, _) => {
                    for (_, a) in args {
                        visit(a, vars)
                    }
                    visit(result, vars)
                }
                _ => {}
            }
        }
        for (_, t) in &sig.parameters {
            visit(t, &mut variables)
        }
        visit(&sig.result, &mut variables);
        let p = Projector {
            runtime: false,
            checker: &c,
            calls,
            view,
            owner: &key,
            parameters: BTreeMap::new(),
            variables: variables.clone(),
            span,
            contracts: Some(contracts),
            owned: Some(owned),
            budget,
        };
        let mut signature = signature(&p, &sig, &[])?;
        let mut generics = allocation::collect(
            budget,
            variables.len(),
            variables.iter().map(|(id, ordinal)| {
                let count = c.requirements[start..]
                    .iter()
                    .filter(|r| {
                        r.ty == Ty::Var(*id)
                            && matches!(r.requirement, Requirement::Equality | Requirement::Order)
                    })
                    .count();
                let mut constraints = allocation::collect(
                    budget,
                    count,
                    c.requirements[start..].iter().filter_map(|r| {
                        if r.ty != Ty::Var(*id) {
                            return None;
                        }
                        match r.requirement {
                            Requirement::Equality => Some(p.text("equality")),
                            Requirement::Order => Some(p.text("order")),
                            _ => None,
                        }
                    }),
                )?;
                constraints.sort_unstable();
                constraints.dedup();
                // Primitive ordinals are bounded by the registered primitive signatures.
                allocation::reserve(budget, 32)?;
                Ok(CheckedGeneric {
                    name: format!("T{ordinal}"),
                    ty: InlineType::Parameter {
                        owner: p.copy(&key)?,
                        ordinal: *ordinal,
                    },
                    constraints,
                })
            }),
        )?;
        generics.sort_unstable_by_key(|g| match g.ty {
            InlineType::Parameter { ordinal, .. } => ordinal,
            _ => unreachable!(),
        });
        signature.generics = generics;
        let ty = signature_type(&p, &signature)?;
        let mut r = row(&DeclarationOrigin { key, public: true }, None, ty, budget)?;
        r.top_level = false;
        r.signature = Some(signature);
        r.availability = if op.available {
            Availability::Available
        } else {
            Availability::Unavailable
        };
        r.availability_reason = (!op.available)
            .then(|| allocation::text(budget, op.diagnostic))
            .transpose()?;
        allocation::push(budget, rows, r)?;
    }
    Ok(())
}

// Actual registered declarations retain their catalog namespace. Compiler-owned
// primitives and carriers without such a declaration use the Builtin namespace.
pub(super) fn core_kind(name: &str) -> SymbolKind {
    match rava_core::resources::shape(name).map(|shape| shape.kind) {
        Some("record") => SymbolKind::Record,
        Some("variant") => SymbolKind::Variant,
        _ => SymbolKind::Builtin,
    }
}
fn core_types(
    checker: &Checker<'_>,
    calls: &Calls,
    view: View,
    owned: &BTreeSet<ModuleIdentity>,
    contracts: &Contracts,
    rows: &mut Vec<CheckedDeclaration>,
    budget: allocation::Alloc<'_>,
) -> Result<(), Diagnostic> {
    fn referenced(
        ty: &InlineType,
        pending: &mut BTreeSet<String>,
        scratch: &mut allocation::Scratch<'_>,
    ) -> Result<(), Diagnostic> {
        match ty {
            InlineType::Named {
                declaration,
                arguments,
                ..
            } => {
                if matches!(declaration.module, ModuleIdentity::Core { .. })
                    && !pending.contains(&declaration.name[0])
                {
                    scratch.grow(768 + 192 + declaration.name[0].len())?;
                    pending.insert(declaration.name[0].clone());
                }
                for arg in arguments {
                    referenced(arg, pending, scratch)?;
                }
            }
            InlineType::Function {
                parameters, result, ..
            } => {
                for parameter in parameters {
                    referenced(&parameter.ty, pending, scratch)?;
                }
                referenced(result, pending, scratch)?;
            }
            InlineType::Validated { value, .. } => referenced(value, pending, scratch)?,
            _ => {}
        }
        Ok(())
    }
    let span = checker.module.tokens.first().expect("checked tokens").span;
    let mut core_indexes = allocation::Scratch::new(budget, 0)?;
    let mut pending = BTreeSet::new();
    for row in rows
        .iter()
        .filter(|r| r.visibility == Visibility::Public || owned.contains(&r.key.module))
    {
        referenced(&row.ty, &mut pending, &mut core_indexes)?;
        if let Some(layout) = &row.layout {
            match layout {
                CheckedLayout::Record { fields } => {
                    for field in fields {
                        referenced(&field.ty, &mut pending, &mut core_indexes)?;
                    }
                }
                CheckedLayout::Variant { cases } => {
                    for case in cases {
                        if let Some(ty) = &case.payload {
                            referenced(ty, &mut pending, &mut core_indexes)?;
                        }
                    }
                }
            }
        }
    }
    let mut visited = BTreeSet::new();
    while let Some(name) = pending.pop_first() {
        if visited.contains(&name) {
            continue;
        }
        core_indexes.grow(768 + 192 + name.len())?;
        visited.insert(name.clone());
        let arity = builtin_arity(&name).unwrap_or(0);
        let _core_type_scratch = allocation::Scratch::new(
            budget,
            768 + 192
                + 4 * name.len()
                + 64
                + arity * (768 + 192 + 4 * std::mem::size_of::<Ty>() + 128),
        )?;
        let key = core_key(&name, core_kind(&name));
        let args = (0..arity)
            .map(|i| Ty::rigid(i, format!("T{i}")))
            .collect::<Vec<_>>();
        let ty = match name.as_str() {
            "Int" => Ty::Int,
            "Number" => Ty::Number,
            "String" => Ty::String,
            "Bool" => Ty::Bool,
            "Unit" => Ty::Unit,
            "Never" => Ty::Never,
            _ => Ty::named(&name, args),
        };
        let p = Projector {
            runtime: false,
            checker,
            calls,
            view,
            owner: &key,
            parameters: (0..arity).map(|i| (i, i)).collect(),
            variables: BTreeMap::new(),
            span,
            contracts: Some(contracts),
            owned: Some(owned),
            budget,
        };
        let form = p.ty(&ty)?;
        let mut row = row(
            &DeclarationOrigin {
                key: key.clone(),
                public: true,
            },
            None,
            form,
            budget,
        )?;
        row.top_level = false;
        if !matches!(row.ty, InlineType::Named { opaque: true, .. }) {
            if let Ok(fields) = checker.fields(&ty, span) {
                let fields = allocation::collect(
                    budget,
                    fields.len(),
                    fields.into_iter().map(|(name, ty, _)| {
                        allocation::reserve(budget, name.capacity())?;
                        Ok(CheckedField {
                            name,
                            ty: p.ty(&ty)?,
                            access: FieldAccess::Public,
                        })
                    }),
                )?;
                for field in &fields {
                    referenced(&field.ty, &mut pending, &mut core_indexes)?;
                    let mut nested_key = p.copy(&key)?;
                    nested_key.kind = SymbolKind::Field;
                    allocation::push(budget, &mut nested_key.name, p.text(&field.name)?)?;
                    let mut nested = row_from_core(nested_key, p.copy(&field.ty)?, budget)?;
                    nested.top_level = false;
                    allocation::push(budget, rows, nested)?;
                }
                row.layout = Some(CheckedLayout::Record { fields });
            } else if let Ok(cases) = checker.cases(&ty, span) {
                let cases = allocation::collect(
                    budget,
                    cases.len(),
                    cases.into_iter().map(|(name, ty)| {
                        allocation::reserve(budget, name.capacity())?;
                        Ok(CheckedCase {
                            name,
                            payload: ty.as_ref().map(|ty| p.ty(ty)).transpose()?,
                        })
                    }),
                )?;
                for case in &cases {
                    if let Some(payload) = &case.payload {
                        referenced(payload, &mut pending, &mut core_indexes)?;
                    }
                    let mut nested_key = p.copy(&key)?;
                    nested_key.kind = SymbolKind::Case;
                    allocation::push(budget, &mut nested_key.name, p.text(&case.name)?)?;
                    allocation::push(
                        budget,
                        rows,
                        row_from_core(nested_key, p.copy(&row.ty)?, budget)?,
                    )?;
                }
                row.layout = Some(CheckedLayout::Variant { cases });
            }
        }
        allocation::push(budget, rows, row)?;
    }
    Ok(())
}
fn row_from_core(
    key: SymbolKey,
    ty: InlineType,
    budget: allocation::Alloc<'_>,
) -> Result<CheckedDeclaration, Diagnostic> {
    let _ = budget;
    let mut row = owned_row(key, true, None, ty);
    row.top_level = false;
    Ok(row)
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use rava_source::{
        SourceLimit, SourceStore,
        diagnostic::{FactValue, Reason},
    };
    #[test]
    fn absent_example_entry_has_complete_diagnostic_evidence() {
        let source = SourceStore::default()
            .add(
                "example.rava",
                b"def main() ret Int =\n  return 42\n",
                SourceLimit::default(),
            )
            .unwrap();
        let span = source.span(0..0).unwrap();
        let mut budget = crate::package::interface::admission::Budget::new(32 * 1024 * 1024, span);
        let entry = SymbolKey {
            module: ModuleIdentity::Standalone { domain: None },
            kind: SymbolKind::Function,
            name: vec!["missing".into()],
        };
        let errors = checked_example_with_budget(
            ast::parse(&source).unwrap(),
            &Calls::default(),
            &entry,
            &mut budget,
        )
        .unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].code, "E_METADATA");
        assert_eq!(errors[0].labels[0].span, span);
        let explanation = errors[0].explanation.as_ref().unwrap();
        explanation.validate().unwrap();
        assert_eq!(explanation.reason, Reason::MetadataReference);
    }
    #[test]
    fn projection_failures_retain_reference_or_depth_evidence_at_the_checked_declaration() {
        let mut store = SourceStore::default();
        store
            .add("other.rava", b"", SourceLimit::default())
            .unwrap();
        let source = store
            .add(
                "model.rava",
                b"type Model has\n  value of Int\n",
                SourceLimit::default(),
            )
            .unwrap();
        let span = source.span(5..10).unwrap();
        assert!(projection_depth(MAX_TYPE_DEPTH - 1, span).is_ok());
        for (error, reason) in [
            (
                failure("A generic type has no declaration owner.", span),
                Reason::MetadataReference,
            ),
            (
                projection_depth(MAX_TYPE_DEPTH, span).unwrap_err(),
                Reason::MetadataLimit,
            ),
        ] {
            assert_eq!(error.code, "E_METADATA");
            assert_eq!(error.labels[0].span, span);
            let explanation = error.explanation.unwrap();
            explanation.validate().unwrap();
            assert_eq!(explanation.reason, reason);
            for fact in &explanation.facts {
                source.slice(fact.origin.unwrap()).unwrap();
            }
            if reason == Reason::MetadataLimit {
                assert!(explanation.facts.iter().any(|fact| matches!(&fact.value, FactValue::Budget { maximum: Some(maximum), observed: Some(observed), .. } if *maximum == (MAX_TYPE_DEPTH - 1) as u64 && *observed == MAX_TYPE_DEPTH as u64)));
            }
        }
    }
}

pub(super) mod row_work;
