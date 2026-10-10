//! Adapter bridge signatures as Descriptor types (Design 61 sections 2 and 4).
//!
//! Each bridge's source types were resolved in its owner module during
//! linking. Here the checker turns them into types, the export projector
//! gives every named type its declaration identity, and a depth-first walk
//! lists each reachable value type with its SDK layout. The owner module's
//! own private types keep their layout; another module's private or opaque
//! types, and types without a value-v1 representation, are refused.
use super::*;
use crate::{package::native::native_error_at, standard_intrinsics::AdapterBridge};
use rava_source::{
    native::{
        ClosedType, LabelledType, Layout, NativeReason, REPRESENTATION_SCHEMA, Representation,
        Signature as ClosedSignature, TypeKey, TypeLayout, VariantCase,
    },
    package_identity::{Digest, ModuleId, ModuleOwner, NominalId},
};

/// One bridge's derived signature and representation closure.
#[derive(Clone, Debug)]
pub(crate) struct BridgeProjection {
    pub adapter: u32,
    pub operation: u32,
    pub representation: Representation,
}

/// Check the linked program and project every reserved bridge.
pub(crate) fn adapter_projections(
    mut module: ast::Module,
    calls: &Calls,
) -> Result<Vec<BridgeProjection>, Vec<Diagnostic>> {
    let calls = &constants::initializers(&mut module, calls)?;
    let mut checker = Checker::with_standard(&module, false, None, calls).map_err(|e| vec![e])?;
    checker.assistance_enabled = false;
    checker.check_all().map_err(|e| vec![e])?;
    if !checker.holes.is_empty() {
        return Err(checker.hole_diagnostics(0));
    }
    calls
        .adapter_bridges
        .iter()
        .map(|bridge| project(&checker, calls, bridge).map_err(|e| vec![e]))
        .collect()
}

fn refused(bridge: &AdapterBridge, detail: String) -> Diagnostic {
    native_error_at(
        format!(
            "operation {} of adapter {}: {detail}",
            bridge.key, bridge.adapter_key
        ),
        NativeReason::InvalidConfiguration,
        &bridge.path,
        bridge.origin,
    )
}

/// Built-in types whose representation Design 61 section 4 leaves to explicit
/// conversions in Rava.
const UNREPRESENTED: &[&str] = &[
    "Set",
    "Dictionary",
    "Group",
    "Text",
    "Json",
    "FiniteDecimal",
    "Float64",
];

struct Walk<'a, 'm> {
    checker: &'a Checker<'m>,
    projector: Projector<'a, 'm>,
    bridge: &'a AdapterBridge,
    types: Vec<TypeLayout>,
    listed: BTreeSet<ClosedType>,
    depth: usize,
}

fn project(
    checker: &Checker<'_>,
    calls: &Calls,
    bridge: &AdapterBridge,
) -> Result<BridgeProjection, Diagnostic> {
    let signature = checker.bridge_signature(bridge)?;
    let owned = BTreeSet::from([bridge.owner.clone()]);
    let owner = core_key("Unit", SymbolKind::Builtin);
    let mut walk = Walk {
        checker,
        projector: Projector {
            runtime: false,
            checker,
            calls,
            view: View::Local,
            owner: &owner,
            parameters: BTreeMap::new(),
            variables: BTreeMap::new(),
            span: bridge.origin,
            contracts: None,
            owned: Some(&owned),
            budget: None,
        },
        bridge,
        types: Vec::new(),
        listed: BTreeSet::new(),
        depth: 0,
    };
    let mut parameters = Vec::with_capacity(signature.parameters.len());
    // A callback parameter needs the operation's scoped-pure callback policy.
    let callbacks = bridge.callback_policy == rava_source::native::CallbackPolicy::ScopedPure;
    for (label, ty) in &signature.parameters {
        parameters.push(LabelledType {
            label: label.clone(),
            value_type: walk.visit(ty, callbacks)?,
        });
    }
    let result = walk.visit(&signature.result, false)?;
    let representation = Representation {
        schema: REPRESENTATION_SCHEMA.into(),
        version: 1,
        signature: ClosedSignature { parameters, result },
        types: walk.types,
    };
    representation
        .check()
        .map_err(|error| refused(bridge, error.detail))?;
    Ok(BridgeProjection {
        adapter: bridge.adapter,
        operation: bridge.operation,
        representation,
    })
}

impl Walk<'_, '_> {
    /// List one type and, the first time, its layout's types depth-first.
    fn visit(&mut self, ty: &Ty, callback: bool) -> Result<ClosedType, Diagnostic> {
        let span = self.bridge.origin;
        let ty = self.checker.solver.resolve_checked(ty, span)?;
        if self.depth >= MAX_TYPE_DEPTH {
            return Err(refused(
                self.bridge,
                "its signature exceeds the type-depth limit".into(),
            ));
        }
        if let Ty::Function(parameters, result, effects) = &ty {
            if !callback {
                return Err(refused(
                    self.bridge,
                    "a function may only be a top-level parameter of an operation whose callback_policy is scoped-pure".into(),
                ));
            }
            if *effects != 0 {
                return Err(refused(self.bridge, "a callback must be pure".into()));
            }
            self.depth += 1;
            let mut labelled = Vec::with_capacity(parameters.len());
            for (label, ty) in parameters {
                labelled.push(LabelledType {
                    label: label.clone(),
                    value_type: self.visit(ty, false)?,
                });
            }
            let result = self.visit(result, false)?;
            self.depth -= 1;
            return Ok(ClosedType::Callback {
                parameters: labelled,
                result: Box::new(result),
                effects: Vec::new(),
            });
        }
        if let Ty::Named(name, _) = &ty
            && UNREPRESENTED.contains(&name.as_str())
        {
            return Err(refused(
                self.bridge,
                format!(
                    "{name} has no value-v1 representation; convert it to a List or another supported value in the Rava wrapper"
                ),
            ));
        }
        let form = self.projector.ty(&ty)?;
        let closed = self.closed(&form)?;
        if !self.listed.insert(closed.clone()) {
            return Ok(closed);
        }
        let index = self.types.len();
        self.types.push(TypeLayout {
            value_type: closed.clone(),
            layout: Layout::Unit,
        });
        self.depth += 1;
        let layout = self.layout(&ty)?;
        self.depth -= 1;
        self.types[index].layout = layout;
        Ok(closed)
    }

    fn layout(&mut self, ty: &Ty) -> Result<Layout, Diagnostic> {
        let span = self.bridge.origin;
        Ok(match ty {
            Ty::Int => Layout::Int,
            Ty::Number => Layout::Number,
            Ty::String => Layout::String,
            Ty::Bool => Layout::Bool,
            Ty::Unit => Layout::Unit,
            Ty::Named(name, arguments) => match (name.as_str(), arguments.len()) {
                ("List", 1) => Layout::List {
                    element: self.visit(&arguments[0], false)?,
                },
                ("Pair", 2) => Layout::Tuple {
                    elements: vec![
                        self.visit(&arguments[0], false)?,
                        self.visit(&arguments[1], false)?,
                    ],
                },
                ("Nat", 0) => Layout::Natural,
                ("Index", 0) => Layout::Index,
                ("Position", 0) => Layout::Position,
                ("Bytes", 0) => Layout::Bytes,
                _ if name.starts_with("$Validated:") => {
                    return Err(refused(
                        self.bridge,
                        "Validated evidence cannot cross a bridge".into(),
                    ));
                }
                _ => {
                    if let Ok(fields) = self.checker.fields(ty, span) {
                        let mut labelled = Vec::with_capacity(fields.len());
                        for (field, ty, _) in fields {
                            labelled.push(LabelledType {
                                label: field,
                                value_type: self.visit(&ty, false)?,
                            });
                        }
                        Layout::Record { fields: labelled }
                    } else if let Ok(cases) = self.checker.cases(ty, span) {
                        let mut layout = Vec::with_capacity(cases.len());
                        for (case, payload) in cases {
                            layout.push(VariantCase {
                                name: case,
                                payload: payload.map(|ty| self.visit(&ty, false)).transpose()?,
                            });
                        }
                        Layout::Variant { cases: layout }
                    } else {
                        return Err(refused(
                            self.bridge,
                            format!("{name} has no value-v1 representation"),
                        ));
                    }
                }
            },
            _ => {
                return Err(refused(
                    self.bridge,
                    "its signature has a type without a value-v1 representation".into(),
                ));
            }
        })
    }

    fn closed(&self, form: &InlineType) -> Result<ClosedType, Diagnostic> {
        let digest = |text: &str| {
            Digest::parse(text).map_err(|_| {
                refused(
                    self.bridge,
                    "a type has no canonical declaration identity".into(),
                )
            })
        };
        match form {
            InlineType::Named {
                declaration,
                arguments,
                opaque,
            } => {
                // Bytes is a runtime-opaque built-in with its own SDK
                // representation (Design 61 section 4).
                let represented = matches!(declaration.module, ModuleIdentity::Core { .. })
                    && declaration.name.len() == 1
                    && declaration.name[0] == "Bytes";
                if *opaque && !represented {
                    return Err(refused(
                        self.bridge,
                        format!(
                            "{} is private to another module or opaque, so its layout cannot cross a bridge",
                            declaration.name.join(".")
                        ),
                    ));
                }
                let module = |owner, domain: &str| ModuleId {
                    owner,
                    domain: domain.into(),
                };
                let declaration_key = match &declaration.module {
                    ModuleIdentity::Core { catalog_digest } => TypeKey::Core {
                        catalog_digest: digest(catalog_digest)?,
                        name: declaration.name.join("."),
                    },
                    ModuleIdentity::Local { instance, domain } => TypeKey::Declared {
                        nominal: NominalId {
                            module: module(
                                ModuleOwner::Local {
                                    instance: digest(instance)?,
                                },
                                domain,
                            ),
                            declaration: declaration.name.clone(),
                        },
                    },
                    ModuleIdentity::Published { instance, domain } => TypeKey::Declared {
                        nominal: NominalId {
                            module: module(
                                ModuleOwner::Published {
                                    instance: digest(instance)?,
                                },
                                domain,
                            ),
                            declaration: declaration.name.clone(),
                        },
                    },
                    ModuleIdentity::Standard {
                        bundle_digest,
                        domain,
                    } => TypeKey::Declared {
                        nominal: NominalId {
                            module: module(
                                ModuleOwner::Standard {
                                    bundle_digest: digest(bundle_digest)?,
                                },
                                domain,
                            ),
                            declaration: declaration.name.clone(),
                        },
                    },
                    _ => {
                        return Err(refused(
                            self.bridge,
                            "a type belongs to a module without a package identity".into(),
                        ));
                    }
                };
                Ok(ClosedType::Value {
                    declaration: declaration_key,
                    arguments: arguments
                        .iter()
                        .map(|argument| self.closed(argument))
                        .collect::<Result<_, _>>()?,
                })
            }
            InlineType::Function { .. } => Err(refused(
                self.bridge,
                "a function may only be a top-level callback parameter".into(),
            )),
            InlineType::Validated { .. } => Err(refused(
                self.bridge,
                "Validated evidence cannot cross a bridge".into(),
            )),
            InlineType::Parameter { .. } | InlineType::Opaque { .. } => Err(refused(
                self.bridge,
                "a bridge signature must be concrete".into(),
            )),
        }
    }
}
