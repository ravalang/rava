//! Bridge bindings that native declarations reserve in their owner modules
//! (Design 61 sections 2 and 3, Design 111 decision 2).
//!
//! Each adapter takes its place in the adapter table by canonical owner and
//! adapter key, and its operations are numbered in key order. An operation's
//! source types are parsed with the language's own type grammar, and every
//! span points at the declaration's original JSON bytes. Linking resolves the
//! types in the owner module, so a binding exists in that module only.
use super::{
    Package,
    native::{self, native_error, native_error_at},
};
use crate::standard_intrinsics::AdapterBridge;
use rava_source::{
    Diagnostic, SourceLimit, SourceSnapshot, SourceStore, Span,
    identity::ModuleIdentity,
    json_input::{self, Document, DocumentBudget, InputError},
    native::*,
    package_identity::{ModuleId, ModuleOwner},
};
use rava_syntax as ast;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Every bridge binding starts with this prefix, so it never reads as an
/// ordinary declaration name.
pub(crate) const BRIDGE_PREFIX: &str = "_rava_adapter_";

/// The adapters a native package graph declares, in adapter-table order.
#[derive(Debug)]
pub(crate) struct BridgeTable {
    pub adapters: Vec<TableAdapter>,
    /// Each declaration's original JSON, retained for diagnostics.
    pub snapshots: Vec<Arc<SourceSnapshot>>,
    /// Each declaration's path in its package, parallel to `snapshots`.
    pub paths: Vec<String>,
}

#[derive(Debug)]
pub(crate) struct TableAdapter {
    pub owner: ModuleId,
    pub module: ModuleIdentity,
    pub adapter_key: String,
    /// Position in `native::declarations` order.
    pub declaration: usize,
    /// The operations in key order, with types not yet resolved.
    pub bridges: Vec<AdapterBridge>,
}

impl BridgeTable {
    /// The declaration path that reserves a bridge.
    pub fn path(&self, bridge: &AdapterBridge) -> &str {
        &self.paths[self.adapters[bridge.adapter as usize].declaration]
    }
    /// One owner module's bridges by binding name.
    pub fn module(&self, module: &ModuleIdentity) -> BTreeMap<String, AdapterBridge> {
        self.adapters
            .iter()
            .filter(|adapter| &adapter.module == module)
            .flat_map(|adapter| adapter.bridges.iter())
            .map(|bridge| (bridge.binding.clone(), bridge.clone()))
            .collect()
    }
}

/// The declaration document's index is bounded by its 4 MiB byte limit.
struct DeclarationBudget(usize);
impl DocumentBudget for DeclarationBudget {
    fn remaining(&self) -> usize {
        self.0
    }
    fn reserve(&mut self, bytes: usize) -> Result<(), InputError> {
        self.0 = self
            .0
            .checked_sub(bytes)
            .ok_or(InputError("The declaration index exceeds its allowance."))?;
        Ok(())
    }
}

fn valid_binding(binding: &str) -> bool {
    binding.len() <= 128
        && binding.strip_prefix(BRIDGE_PREFIX).is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

/// The bridge table of a package graph's declarations; None when the graph
/// declares no native code. Admission and the native context are checked by
/// the commands that build or run, not here.
pub(crate) fn table(package: &Package) -> Result<Option<BridgeTable>, Diagnostic> {
    let Some(graph) = package.resolved_sources() else {
        return Ok(None);
    };
    let normalized = graph.normalized_nodes();
    table_from(native::declaration_sources(
        graph.discovery().nodes(),
        |node| {
            normalized
                .iter()
                .find(|row| row.node() == node.id())
                .map(|row| row.instance_digest().clone())
        },
    )?)
}

/// The bridge table of captured declarations.
pub(crate) fn table_from(
    declarations: Vec<native::DeclarationSource<'_>>,
) -> Result<Option<BridgeTable>, Diagnostic> {
    if declarations.is_empty() {
        return Ok(None);
    }
    let mut snapshots = Vec::with_capacity(declarations.len());
    let mut adapters = Vec::with_capacity(declarations.len());
    for (index, declaration) in declarations.iter().enumerate() {
        let path = declaration.path;
        let snapshot = Arc::new(declaration.snapshot.clone());
        let whole = snapshot
            .span(0..snapshot.text().len())
            .expect("whole declaration");
        let bytes = snapshot.text().as_bytes();
        let invalid = |error: InputError| {
            native_error_at(
                format!("{path}: {error}"),
                NativeReason::UnsupportedSchema,
                path,
                whole,
            )
        };
        let document = Document::parse(
            bytes,
            MAX_DECLARATION_BYTES,
            &mut DeclarationBudget(64 * MAX_DECLARATION_BYTES),
        )
        .map_err(invalid)?;
        let at = |value: json_input::Value<'_>| snapshot.span(value.range()).unwrap_or(whole);
        let root = document.root();
        let authored = &declaration.declaration;
        if authored.profile == AdapterProfile::DomainV1 {
            return Err(native_error_at(
                "a domain-v1 adapter needs a host extension that its domain registers; none is registered for external packages",
                NativeReason::InvalidConfiguration,
                path,
                at(root.field("profile").map_err(invalid)?),
            ));
        }
        let module = match &declaration.owner.owner {
            ModuleOwner::Local { instance } => ModuleIdentity::Local {
                instance: instance.as_str().into(),
                domain: declaration.owner.domain.clone(),
            },
            ModuleOwner::Published { instance } => ModuleIdentity::Published {
                instance: instance.as_str().into(),
                domain: declaration.owner.domain.clone(),
            },
            _ => {
                return Err(native_error_at(
                    "a native declaration's owner module must belong to a local or published package",
                    NativeReason::InvalidConfiguration,
                    path,
                    whole,
                ));
            }
        };
        let operation_values: Vec<json_input::Value<'_>> = root
            .field("operations")
            .and_then(|operations| operations.array(MAX_OPERATIONS))
            .map_err(invalid)?
            .collect();
        let mut order: Vec<usize> = (0..authored.operations.len()).collect();
        order.sort_by(|left, right| {
            authored.operations[*left]
                .key
                .cmp(&authored.operations[*right].key)
        });
        let mut bridges = Vec::with_capacity(order.len());
        for (operation_index, &position) in order.iter().enumerate() {
            let operation = &authored.operations[position];
            let value = operation_values[position];
            let origin = at(value.field("bridge_binding").map_err(invalid)?);
            if !valid_binding(&operation.bridge_binding) {
                return Err(native_error_at(
                    format!(
                        "bridge binding {:?} must be {BRIDGE_PREFIX} followed by lowercase ASCII letters, digits and underscores",
                        operation.bridge_binding
                    ),
                    NativeReason::InvalidConfiguration,
                    path,
                    origin,
                ));
            }
            // A value-v1 operation has no effects, grants or resource uses;
            // a requested role is refused, not dropped (Design 61 N19).
            let requested = operation
                .effects
                .first()
                .map(|effect| ("effects", format!("effect `{effect}`")))
                .or_else(|| {
                    operation
                        .grants
                        .first()
                        .map(|grant| ("grants", format!("grant kind `{}`", grant.nominal_kind)))
                })
                .or_else(|| {
                    operation.resource_uses.first().map(|resource| {
                        (
                            "resource_uses",
                            format!("resource kind `{}`", resource.nominal_kind),
                        )
                    })
                });
            if let Some((field, role)) = requested {
                return Err(native_error_at(
                    format!(
                        "operation {} of adapter {} requests {role}; value-v1 adapters have no effects, grants or resources",
                        operation.key, authored.adapter_key
                    ),
                    NativeReason::InvalidConfiguration,
                    path,
                    at(value.field(field).map_err(invalid)?),
                ));
            }
            let signature = value.field("signature").map_err(invalid)?;
            let parameter_values: Vec<json_input::Value<'_>> = signature
                .field("parameters")
                .and_then(|parameters| parameters.array(256))
                .map_err(invalid)?
                .collect();
            let mut labels = BTreeSet::new();
            let mut parameters = Vec::with_capacity(parameter_values.len());
            for (parameter, value) in operation.signature.parameters.iter().zip(parameter_values) {
                if !labels.insert(parameter.label.as_str()) {
                    return Err(native_error_at(
                        format!(
                            "operation {} repeats the parameter label {:?}",
                            operation.key, parameter.label
                        ),
                        NativeReason::InvalidConfiguration,
                        path,
                        at(value.field("label").map_err(invalid)?),
                    ));
                }
                let ty = source_type(
                    &snapshot,
                    value.field("type").map_err(invalid)?,
                    &parameter.source_type,
                    path,
                    &format!(
                        "the type of operation {}'s parameter {}",
                        operation.key, parameter.label
                    ),
                )?;
                parameters.push((parameter.label.clone(), ty));
            }
            let result = source_type(
                &snapshot,
                signature.field("result").map_err(invalid)?,
                &operation.signature.result,
                path,
                &format!("the result type of operation {}", operation.key),
            )?;
            bridges.push(AdapterBridge {
                adapter: 0,
                operation: operation_index as u32,
                owner: module.clone(),
                path: path.to_string(),
                adapter_key: authored.adapter_key.clone(),
                key: operation.key.clone(),
                binding: operation.bridge_binding.clone(),
                parameters,
                result,
                callback_policy: operation.callback_policy,
                origin,
            });
        }
        adapters.push(TableAdapter {
            owner: declaration.owner.clone(),
            module,
            adapter_key: authored.adapter_key.clone(),
            declaration: index,
            bridges,
        });
        snapshots.push(snapshot);
    }
    // Design 61: sort by (canonical Owner, adapter_key).
    let mut keyed = Vec::with_capacity(adapters.len());
    for adapter in adapters {
        let owner = encode_record(&adapter.owner, 64 * 1024)
            .map_err(|error| native_error(error.detail, error.reason))?;
        keyed.push((owner, adapter));
    }
    keyed.sort_by(|left, right| {
        (&left.0, &left.1.adapter_key).cmp(&(&right.0, &right.1.adapter_key))
    });
    for pair in keyed.windows(2) {
        let (owner, adapter) = (&pair[1].0, &pair[1].1);
        if *owner == pair[0].0 && adapter.adapter_key == pair[0].1.adapter_key {
            return Err(native_error_at(
                format!(
                    "module {} declares adapter {} twice",
                    adapter.owner.domain, adapter.adapter_key
                ),
                NativeReason::InvalidConfiguration,
                declarations[adapter.declaration].path,
                snapshots[adapter.declaration]
                    .span(0..snapshots[adapter.declaration].text().len())
                    .expect("whole declaration"),
            ));
        }
    }
    let mut bindings: BTreeMap<(ModuleIdentity, String), Span> = BTreeMap::new();
    let mut adapters = Vec::with_capacity(keyed.len());
    for (index, (_, mut adapter)) in keyed.into_iter().enumerate() {
        for bridge in &mut adapter.bridges {
            bridge.adapter = index as u32;
            if bindings
                .insert(
                    (adapter.module.clone(), bridge.binding.clone()),
                    bridge.origin,
                )
                .is_some()
            {
                return Err(native_error_at(
                    format!(
                        "module {} reserves the bridge binding {} twice",
                        adapter.owner.domain, bridge.binding
                    ),
                    NativeReason::InvalidConfiguration,
                    declarations[adapter.declaration].path,
                    bridge.origin,
                ));
            }
        }
        adapters.push(adapter);
    }
    Ok(Some(BridgeTable {
        adapters,
        snapshots,
        paths: declarations.iter().map(|d| d.path.to_string()).collect(),
    }))
}

/// Parse one source type and map its spans onto the declaration's original
/// bytes; a string with escapes maps every span to the complete string.
fn source_type(
    snapshot: &SourceSnapshot,
    value: json_input::Value<'_>,
    text: &str,
    path: &str,
    what: &str,
) -> Result<ast::Type, Diagnostic> {
    let whole = snapshot
        .span(value.range())
        .expect("declaration string range");
    let plain = value.plain_text_range();
    let map = |span: Span| {
        plain
            .as_ref()
            .and_then(|range| {
                snapshot
                    .span(range.start + span.range().start..range.start + span.range().end)
                    .ok()
            })
            .unwrap_or(whole)
    };
    let temporary = SourceStore::default()
        .add(what, text.as_bytes(), SourceLimit::default())
        .map_err(|error| {
            native_error_at(
                format!("{what}: {error}"),
                NativeReason::InvalidConfiguration,
                path,
                whole,
            )
        })?;
    match rava_syntax::parse_type(&temporary) {
        Ok(mut ty) => {
            remap(&mut ty, &map);
            Ok(ty)
        }
        Err(error) => Err(native_error_at(
            format!("{what} is not one Rava type: {}", error.message),
            NativeReason::InvalidConfiguration,
            path,
            error.labels.first().map_or(whole, |label| map(label.span)),
        )),
    }
}

fn remap(ty: &mut ast::Type, map: &dyn Fn(Span) -> Span) {
    match ty {
        ast::Type::Named(named) => named.span = map(named.span),
        ast::Type::Applied(applied) => {
            applied.span = map(applied.span);
            for argument in &mut applied.arguments {
                remap(argument, map);
            }
        }
        ast::Type::Function(function) => {
            function.span = map(function.span);
            for span in function
                .parameter_spans
                .iter_mut()
                .chain(function.effect_spans.iter_mut())
                .chain(function.effects_span.iter_mut())
            {
                *span = map(*span);
            }
            for (_, parameter) in &mut function.parameters {
                remap(parameter, map);
            }
            remap(&mut function.result, map);
        }
        _ => {}
    }
}
