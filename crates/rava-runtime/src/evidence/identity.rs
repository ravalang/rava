//! Public identities projected from checked forms and explicit visibility.
use super::{EvidenceBuilder, OmissionCause, Runtime, RuntimeError, evidence_error};
use crate::metadata::TypeMetadata;
use rava_source::identity::{
    InlineParameter, InlineType, ModuleIdentity, PublicTypeIdentity, SymbolKey, SymbolKind,
};
use std::collections::BTreeMap;

pub(super) struct Identities {
    opaque: Vec<u32>,
}

enum Failure {
    Unavailable,
    Limit,
    Runtime(RuntimeError),
}
type Result<T> = std::result::Result<T, Failure>;

struct Projector<'a> {
    metadata: &'a BTreeMap<u32, TypeMetadata>,
    opaque: &'a mut Vec<u32>,
    steps: &'a mut u64,
    maximum_steps: Option<u64>,
    bytes: usize,
    limit: usize,
    scratch: usize,
    available: usize,
    project: bool,
}

impl Identities {
    pub(super) fn new() -> Self {
        Self { opaque: Vec::new() }
    }
    pub(super) fn project(
        &mut self,
        runtime: &mut Runtime,
        kind: u32,
        snapshot: Option<&str>,
        builder: &mut EvidenceBuilder,
    ) -> std::result::Result<Option<PublicTypeIdentity>, RuntimeError> {
        let mut projector = Projector {
            metadata: &runtime.metadata,
            opaque: &mut self.opaque,
            steps: &mut runtime.steps,
            maximum_steps: runtime.limits.steps,
            bytes: 0,
            limit: builder.remaining_bytes(),
            scratch: 0,
            available: runtime
                .heap_budget
                .saturating_sub(runtime.charged_bytes)
                .saturating_sub(runtime.collection_temporary),
            project: false,
        };
        let result = (|| {
            let form = projector.kind(kind, 0)?;
            let snapshot = if projector.project {
                let snapshot = snapshot
                    .filter(|s| rava_source::identity::valid_digest(s))
                    .ok_or(Failure::Unavailable)?;
                Some(projector.text(snapshot)?)
            } else {
                None
            };
            let identity = PublicTypeIdentity { snapshot, form };
            identity
                .field_bytes(projector.limit)
                .map_err(|_| Failure::Limit)?;
            Ok(identity)
        })();
        match result {
            Ok(identity) => Ok(Some(identity)),
            Err(Failure::Runtime(error)) => Err(error),
            Err(failure) => {
                builder
                    .omit(
                        match failure {
                            Failure::Unavailable => OmissionCause::Unavailable,
                            _ => OmissionCause::Limit,
                        },
                        None,
                    )
                    .map_err(evidence_error)?;
                Ok(None)
            }
        }
    }
}

impl Projector<'_> {
    fn work(&mut self, amount: usize) -> Result<()> {
        let next = self.steps.checked_add(amount as u64).ok_or_else(|| {
            Failure::Runtime(RuntimeError::budget("execution step", u64::MAX, None))
        })?;
        if let Some(maximum) = self.maximum_steps
            && next > maximum
        {
            return Err(Failure::Runtime(RuntimeError::budget(
                "execution step",
                maximum,
                Some(next),
            )));
        }
        *self.steps = next;
        Ok(())
    }
    fn reserve(&mut self, size: usize) -> Result<()> {
        self.scratch = self.scratch.checked_add(size).ok_or(Failure::Limit)?;
        if self.scratch > self.available {
            return Err(Failure::Runtime(RuntimeError::budget(
                "diagnostic identity scratch bytes",
                self.available as u64,
                Some(self.scratch as u64),
            )));
        }
        Ok(())
    }
    fn vector<T>(&mut self, length: usize) -> Result<Vec<T>> {
        self.reserve(
            length
                .checked_mul(std::mem::size_of::<T>())
                .ok_or(Failure::Limit)?,
        )?;
        let mut result = Vec::new();
        result.try_reserve_exact(length).map_err(|_| {
            Failure::Runtime(RuntimeError::allocation(
                "diagnostic identity scratch bytes",
                None,
            ))
        })?;
        Ok(result)
    }
    fn text(&mut self, value: &str) -> Result<String> {
        self.bytes = self.bytes.checked_add(value.len()).ok_or(Failure::Limit)?;
        if self.bytes > self.limit {
            return Err(Failure::Limit);
        }
        self.work(value.len())?;
        self.reserve(value.len())?;
        let mut result = String::new();
        result.try_reserve_exact(value.len()).map_err(|_| {
            Failure::Runtime(RuntimeError::allocation(
                "diagnostic identity text",
                Some(value.len() as u64),
            ))
        })?;
        result.push_str(value);
        Ok(result)
    }
    fn key(&mut self, key: &SymbolKey) -> Result<SymbolKey> {
        let module = match &key.module {
            ModuleIdentity::Project { domain } => {
                self.project = true;
                ModuleIdentity::Project {
                    domain: self.text(domain)?,
                }
            }
            ModuleIdentity::Standalone { domain } => {
                self.project = true;
                ModuleIdentity::Standalone {
                    domain: domain.as_deref().map(|s| self.text(s)).transpose()?,
                }
            }
            ModuleIdentity::Core { catalog_digest } => ModuleIdentity::Core {
                catalog_digest: self.text(catalog_digest)?,
            },
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => ModuleIdentity::Standard {
                bundle_digest: self.text(bundle_digest)?,
                domain: self.text(domain)?,
            },
            ModuleIdentity::Local { instance, domain } => ModuleIdentity::Local {
                instance: self.text(instance)?,
                domain: self.text(domain)?,
            },
            ModuleIdentity::Published { instance, domain } => ModuleIdentity::Published {
                instance: self.text(instance)?,
                domain: self.text(domain)?,
            },
        };
        let mut name = self.vector(key.name.len())?;
        for part in &key.name {
            name.push(self.text(part)?);
        }
        Ok(SymbolKey {
            module,
            kind: key.kind,
            name,
        })
    }
    fn opaque(&mut self, kind: u32) -> Result<InlineType> {
        let mut found = None;
        for index in 0..self.opaque.len() {
            self.work(1)?;
            if self.opaque[index] == kind {
                found = Some(index);
                break;
            }
        }
        let token = if let Some(index) = found {
            index
        } else {
            if self.opaque.len() == self.opaque.capacity() {
                let capacity = self.opaque.capacity().saturating_mul(2).max(8);
                self.reserve((capacity - self.opaque.capacity()) * std::mem::size_of::<u32>())?;
                self.opaque
                    .try_reserve_exact(capacity - self.opaque.len())
                    .map_err(|_| {
                        Failure::Runtime(RuntimeError::allocation(
                            "diagnostic opaque identities",
                            None,
                        ))
                    })?;
            }
            self.opaque.push(kind);
            self.opaque.len() - 1
        };
        self.bytes += if token == 0 {
            1
        } else {
            token.ilog10() as usize + 1
        };
        if self.bytes > self.limit {
            return Err(Failure::Limit);
        }
        Ok(InlineType::Opaque { token })
    }
    fn kind(&mut self, kind: u32, depth: usize) -> Result<InlineType> {
        self.work(1)?;
        if depth > 128 {
            return Err(Failure::Limit);
        }
        if kind <= 4 {
            let name = ["Int", "Bool", "Unit", "Number", "String"][kind as usize];
            return Ok(InlineType::Named {
                declaration: SymbolKey {
                    module: ModuleIdentity::Core {
                        catalog_digest: self.text(rava_stdlib::CORE_CATALOG_DIGEST)?,
                    },
                    kind: SymbolKind::Builtin,
                    name: vec![self.text(name)?],
                },
                arguments: Vec::new(),
                opaque: false,
            });
        }
        let metadata = self.metadata.get(&kind).ok_or(Failure::Unavailable)?;
        let form = metadata.form.as_ref().ok_or(Failure::Unavailable)?;
        if matches!(form, InlineType::Validated { .. }) && metadata.rule_public != Some(true) {
            return self.opaque(kind);
        }
        if let Some(nominal) = &metadata.nominal
            && !nominal.public
            && !matches!(form, InlineType::Named { declaration, opaque: true, .. }
                if nominal.declaration.kind == SymbolKind::Builtin
                    && rava_core::standard::CARRIERS
                        .iter()
                        .any(|carrier| nominal.declaration.name == [carrier.kernel])
                    && declaration.kind == SymbolKind::Alias)
        {
            return self.opaque(kind);
        }
        self.form(form, depth)
    }
    fn nested(&mut self, form: &InlineType, depth: usize) -> Result<InlineType> {
        if let InlineType::Named {
            declaration,
            arguments,
            opaque: false,
        } = form
            && matches!(&declaration.module, ModuleIdentity::Core { catalog_digest }
                if catalog_digest == rava_stdlib::CORE_CATALOG_DIGEST)
            && declaration.kind == SymbolKind::Builtin
            && arguments.is_empty()
            && declaration.name.len() == 1
            && let Some(kind) = ["Int", "Bool", "Unit", "Number", "String"]
                .iter()
                .position(|name| *name == declaration.name[0])
        {
            return self.kind(kind as u32, depth);
        }
        for (kind, metadata) in self.metadata {
            self.work(metadata.form_bytes.max(1))?;
            if metadata.form.as_ref() == Some(form) {
                return self.kind(*kind, depth);
            }
        }
        Err(Failure::Unavailable)
    }
    fn form(&mut self, form: &InlineType, depth: usize) -> Result<InlineType> {
        match form {
            InlineType::Named {
                declaration,
                arguments,
                opaque,
            } => {
                let declaration = self.key(declaration)?;
                let mut copied = self.vector(arguments.len())?;
                for argument in arguments {
                    copied.push(self.nested(argument, depth + 1)?);
                }
                Ok(InlineType::Named {
                    declaration,
                    arguments: copied,
                    opaque: *opaque,
                })
            }
            InlineType::Function {
                parameters,
                result,
                effects,
            } => {
                let mut copied = self.vector(parameters.len())?;
                for parameter in parameters {
                    copied.push(InlineParameter {
                        label: self.text(&parameter.label)?,
                        ty: self.nested(&parameter.ty, depth + 1)?,
                    });
                }
                self.reserve(std::mem::size_of::<InlineType>())?;
                let result = Box::new(self.nested(result, depth + 1)?);
                let mut copied_effects = self.vector(effects.len())?;
                for effect in effects {
                    copied_effects.push(self.text(effect)?);
                }
                Ok(InlineType::Function {
                    parameters: copied,
                    result,
                    effects: copied_effects,
                })
            }
            InlineType::Validated {
                value,
                rule,
                fingerprint,
            } => {
                self.reserve(std::mem::size_of::<InlineType>())?;
                Ok(InlineType::Validated {
                    value: Box::new(self.nested(value, depth + 1)?),
                    rule: self.key(rule)?,
                    fingerprint: self.text(fingerprint)?,
                })
            }
            InlineType::Parameter { .. } | InlineType::Opaque { .. } => Err(Failure::Unavailable),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn private_kinds(count: u32, maximum: Option<u64>) -> (bool, u64, usize) {
        let metadata = BTreeMap::new();
        let mut opaque = Vec::new();
        let mut steps = 0;
        let mut projector = Projector {
            metadata: &metadata,
            opaque: &mut opaque,
            steps: &mut steps,
            maximum_steps: maximum,
            bytes: 0,
            limit: 32_768,
            scratch: 0,
            available: 32_768,
            project: false,
        };
        let completed = (0..count).all(|kind| projector.opaque(kind).is_ok());
        (completed, steps, opaque.len())
    }
    #[test]
    fn private_identity_lookup_accounts_for_distinct_kind_comparisons() {
        let (done, first, _) = private_kinds(32, None);
        assert!(done);
        let (done, doubled, _) = private_kinds(64, None);
        assert!(done);
        assert!(doubled > first * 2);
        let (done, limited, retained) = private_kinds(64, Some(first));
        assert!(!done);
        assert_eq!(limited, first);
        assert_eq!(retained, 32);
    }
}
