//! Projection selected by checked declarations, over already retained values.
use super::families::{self, Carrier, Shape};
use super::{ProjectionContext, evidence_error, identity};
use crate::{Runtime, RuntimeError};
use rava_source::{
    Diagnostic, Label,
    diagnostic::{Fact, FactValue, Knowledge, Reason, SourcePresentation},
    evidence::{
        EvidenceBuilder, FailureRelation, MAX_DEPTH, MAX_FACTS, MAX_FIELD_BYTES, ObservationOrigin,
        OmissionCause, Visit,
    },
    identity::{InlineType, PublicCaseIdentity, SymbolKind},
};

#[derive(Clone, Copy)]
pub(super) struct RelatedWork {
    pub(super) value: u64,
    pub(super) kind: u32,
    pub(super) depth: usize,
    pub(super) settled: bool,
}

pub(super) struct Projector<'a, 'c> {
    pub(super) runtime: &'a mut Runtime,
    pub(super) builder: EvidenceBuilder,
    identities: identity::Identities,
    pub(super) context: &'a ProjectionContext<'c>,
    visited: [(u64, u32); MAX_FACTS],
    visited_len: usize,
    wrappers: [(u64, u32); MAX_DEPTH],
    wrapper_len: usize,
    related: [Option<RelatedWork>; MAX_FACTS],
    related_len: usize,
}

impl Runtime {
    /// Project a retained failure through registered typed adapters. This method
    /// performs no output and never evaluates rules or callbacks.
    pub fn project_failure(
        &mut self,
        value: u64,
        kind: u32,
        code: &'static str,
        context: &ProjectionContext<'_>,
    ) -> Result<Diagnostic, RuntimeError> {
        self.task_checkpoint()?;
        self.tick()?;
        if !self.schemas_sealed {
            return Err(RuntimeError::InvalidKind);
        }
        self.validate_value(value, kind)?;
        let temporary = self.collection_temporary;
        let result = (|| {
            self.temporary(MAX_FACTS, std::mem::size_of::<Fact>() + 96)?;
            self.temporary(4, MAX_FIELD_BYTES)?;
            let mut builder =
                EvidenceBuilder::new(Reason::LibraryFailure).map_err(evidence_error)?;
            builder.source_presentation(SourcePresentation::LocationOnly);
            let mut projection = Projector {
                runtime: self,
                builder,
                identities: identity::Identities::new(),
                context,
                visited: [(0, 0); MAX_FACTS],
                visited_len: 0,
                wrappers: [(0, 0); MAX_DEPTH],
                wrapper_len: 0,
                related: [None; MAX_FACTS],
                related_len: 0,
            };
            projection.reason(value, kind, 1)?;
            projection.flush_related(0)?;
            let mut diagnostic = projection
                .builder
                .finish_diagnostic(
                    code,
                    "The operation returned a failure.",
                    std::iter::empty(),
                )
                .map_err(evidence_error)?;
            if let Some(span) = context.declaration {
                diagnostic.labels.push(Label {
                    span,
                    message: String::new(),
                    primary: true,
                });
            }
            Ok(diagnostic)
        })();
        self.collection_temporary = temporary;
        result
    }
}

impl Projector<'_, '_> {
    pub(super) fn work(&mut self, amount: usize) -> Result<(), RuntimeError> {
        let next = self
            .runtime
            .steps
            .checked_add(amount as u64)
            .ok_or_else(|| RuntimeError::budget("execution step", u64::MAX, None))?;
        if let Some(maximum) = self.runtime.limits.steps
            && next > maximum
        {
            return Err(RuntimeError::budget("execution step", maximum, Some(next)));
        }
        self.runtime.steps = next;
        Ok(())
    }
    pub(super) fn omitted(&mut self, cause: OmissionCause) -> Result<(), RuntimeError> {
        self.builder.omit(cause, None).map_err(evidence_error)
    }
    pub(super) fn carrier(&mut self, kind: u32, expected: Carrier) -> Result<(), RuntimeError> {
        self.work(families::CARRIERS.len())?;
        let nominal = self
            .runtime
            .metadata
            .get(&kind)
            .and_then(|m| m.nominal.as_ref())
            .ok_or(RuntimeError::InvalidKind)?;
        let descriptor = families::lookup_carrier(&nominal.declaration)
            .filter(|d| d.carrier == expected)
            .ok_or(RuntimeError::InvalidKind)?;
        self.shape(kind, descriptor.parameters, descriptor.shape)
    }
    fn shape(&mut self, kind: u32, parameters: &[&str], shape: Shape) -> Result<(), RuntimeError> {
        let cost = match shape {
            Shape::Record(fields) => fields
                .iter()
                .map(|f| f.ty.len().saturating_mul(f.ty.len()) + f.name.len() + 1)
                .sum(),
            Shape::Variant(cases) => cases
                .iter()
                .map(|c| {
                    c.payload.map_or(0, |p| p.len().saturating_mul(p.len())) + c.name.len() + 1
                })
                .sum(),
            Shape::Scalar => 1,
        };
        self.work(cost)?;
        let nominal = self
            .runtime
            .metadata
            .get(&kind)
            .and_then(|m| m.nominal.as_ref())
            .ok_or(RuntimeError::InvalidKind)?;
        if nominal.arguments.len() != parameters.len() {
            return Err(RuntimeError::InvalidKind);
        }
        match shape {
            Shape::Record(fields) => {
                let actual = &self.runtime.schema(kind)?.fields;
                if actual.len() != fields.len()
                    || actual.iter().zip(fields).any(|(actual, expected)| {
                        actual.name != expected.name
                            || actual.kind.is_none_or(|kind| {
                                !self.pattern(kind, expected.ty, parameters, &nominal.arguments, 0)
                            })
                    })
                {
                    return Err(RuntimeError::InvalidKind);
                }
            }
            Shape::Variant(cases) => {
                let actual = &self.runtime.variant_schema(kind)?.cases;
                if actual.len() != cases.len()
                    || actual.iter().zip(cases).any(|(actual, expected)| {
                        actual.name != expected.name
                            || match (
                                actual.payload_kind.filter(|k| *k != crate::NO_PAYLOAD),
                                expected.payload,
                            ) {
                                (None, None) => false,
                                (Some(kind), Some(pattern)) => {
                                    !self.pattern(kind, pattern, parameters, &nominal.arguments, 0)
                                }
                                _ => true,
                            }
                    })
                {
                    return Err(RuntimeError::InvalidKind);
                }
            }
            Shape::Scalar if kind == 4 => (),
            Shape::Scalar => return Err(RuntimeError::InvalidKind),
        }
        Ok(())
    }

    fn pattern(
        &self,
        kind: u32,
        pattern: &str,
        parameters: &[&str],
        bindings: &[u32],
        depth: usize,
    ) -> bool {
        if depth > 16 {
            return false;
        }
        let (name, body) = match pattern.split_once('<') {
            Some((name, tail)) => match tail.strip_suffix('>') {
                Some(body) => (name, Some(body)),
                None => return false,
            },
            None => (pattern, None),
        };
        if let Some(index) = parameters.iter().position(|parameter| *parameter == name) {
            return body.is_none() && bindings.get(index) == Some(&kind);
        }
        if let Some(expected) = match name {
            "Int" => Some(0),
            "Bool" => Some(1),
            "Unit" => Some(2),
            "Number" => Some(3),
            "String" => Some(4),
            _ => None,
        } {
            return body.is_none() && kind == expected;
        }
        let Some(nominal) = self
            .runtime
            .metadata
            .get(&kind)
            .and_then(|m| m.nominal.as_ref())
        else {
            return false;
        };
        let declaration = &nominal.declaration;
        if declaration.name.len() != 1 {
            return false;
        }
        let matched = if let Some((domain, name)) = name.rsplit_once('.') {
            matches!(&declaration.module, rava_source::identity::ModuleIdentity::Standard { domain: actual, bundle_digest } if actual == domain && bundle_digest == rava_stdlib::BUNDLE_DIGEST)
                && declaration.name[0] == name
                && (families::lookup(declaration).is_some()
                    || families::lookup_carrier(declaration).is_some())
        } else {
            matches!(&declaration.module, rava_source::identity::ModuleIdentity::Core { catalog_digest } if catalog_digest == rava_stdlib::CORE_CATALOG_DIGEST)
                && declaration.name[0] == name
                && declaration.kind
                    == match rava_core::resources::shape(name).map(|shape| shape.kind) {
                        Some("record") => SymbolKind::Record,
                        Some("variant") => SymbolKind::Variant,
                        _ => SymbolKind::Builtin,
                    }
        };
        if !matched {
            return false;
        }
        let Some(body) = body else {
            return nominal.arguments.is_empty();
        };
        let mut nesting = 0usize;
        let mut start = 0;
        let mut index = 0;
        for (position, byte) in body
            .bytes()
            .enumerate()
            .chain(std::iter::once((body.len(), b',')))
        {
            match byte {
                b'<' => nesting += 1,
                b'>' => match nesting.checked_sub(1) {
                    Some(next) => nesting = next,
                    None => return false,
                },
                b',' if nesting == 0 => {
                    let Some(kind) = nominal.arguments.get(index) else {
                        return false;
                    };
                    if !self.pattern(
                        *kind,
                        &body[start..position],
                        parameters,
                        bindings,
                        depth + 1,
                    ) {
                        return false;
                    }
                    index += 1;
                    start = position + 1;
                }
                _ => (),
            }
        }
        nesting == 0 && index == nominal.arguments.len()
    }
    pub(super) fn field(
        &mut self,
        value: u64,
        kind: u32,
        index: usize,
    ) -> Result<(u64, u32), RuntimeError> {
        self.work(1)?;
        Ok((
            self.runtime.rf(value, kind, index)?,
            self.runtime.field_kind(kind, index)?,
        ))
    }
    pub(super) fn payload(
        &mut self,
        value: u64,
        kind: u32,
    ) -> Result<Option<(u64, u32, usize)>, RuntimeError> {
        self.work(1)?;
        let node = self.runtime.variant(value, kind)?;
        node.payload
            .map(|value| {
                Ok((
                    value,
                    self.runtime.payload_kind(kind, node.case)?,
                    node.case,
                ))
            })
            .transpose()
    }
    pub(super) fn reason(
        &mut self,
        value: u64,
        kind: u32,
        depth: usize,
    ) -> Result<Option<usize>, RuntimeError> {
        if self.builder.stopped() {
            return Ok(None);
        }
        self.work(1)?;
        if depth > MAX_DEPTH {
            self.omitted(OmissionCause::Limit)?;
            return Ok(None);
        }
        if self
            .runtime
            .metadata
            .get(&kind)
            .and_then(|m| m.nominal.as_ref())
            .and_then(|n| families::lookup_carrier(&n.declaration))
            .is_some_and(|d| d.carrier == Carrier::Failure)
        {
            self.carrier(kind, Carrier::Failure)?;
            let nominal = self
                .runtime
                .metadata
                .get(&kind)
                .and_then(|m| m.nominal.as_ref())
                .ok_or(RuntimeError::InvalidKind)?;
            if self.runtime.field_kind(kind, 0)? != nominal.arguments[0]
                || self.runtime.field_kind(kind, 1)? != nominal.arguments[1]
            {
                return Err(RuntimeError::InvalidKind);
            }
            self.work(self.wrapper_len)?;
            if self.wrappers[..self.wrapper_len].contains(&(value, kind)) {
                self.omitted(OmissionCause::Unavailable)?;
                return Ok(None);
            }
            if self.wrapper_len == MAX_DEPTH {
                self.omitted(OmissionCause::Limit)?;
                return Ok(None);
            }
            self.wrappers[self.wrapper_len] = (value, kind);
            self.wrapper_len += 1;
            let result = (|| {
                let (reason, reason_kind) = self.field(value, kind, 0)?;
                let root = self.reason(reason, reason_kind, depth + 1)?;
                if !self.builder.stopped() {
                    let (value, kind) = self.field(value, kind, 1)?;
                    self.context(value, kind, depth + 1)?;
                }
                Ok(root.filter(|index| *index < self.builder.fact_count()))
            })();
            self.wrapper_len -= 1;
            return result;
        }
        self.work(families::FAMILIES.len())?;
        let descriptor = self
            .runtime
            .metadata
            .get(&kind)
            .and_then(|m| m.nominal.as_ref())
            .and_then(|n| families::lookup(&n.declaration));
        if let Some(descriptor) = descriptor {
            self.shape(kind, descriptor.parameters, descriptor.shape)?;
        }
        let Some(ty) = self.identities.project(
            self.runtime,
            kind,
            self.context.snapshot,
            &mut self.builder,
        )?
        else {
            return Ok(None);
        };
        let termination = self
            .runtime
            .metadata
            .get(&kind)
            .and_then(|m| m.nominal.as_ref())
            .and_then(|n| families::lookup_carrier(&n.declaration))
            .filter(|d| d.carrier == Carrier::TerminationReason);
        if termination.is_some() {
            self.carrier(kind, Carrier::TerminationReason)?;
        }
        let case_descriptor = descriptor
            .and_then(|d| {
                if matches!(d.shape, Shape::Variant(_)) {
                    d.case(self.runtime.variant(value, kind).ok()?.case)
                } else {
                    None
                }
            })
            .or_else(|| {
                termination.and_then(|d| d.case(self.runtime.variant(value, kind).ok()?.case))
            });
        let mut case = None;
        if let Some(selected) = case_descriptor
            && let InlineType::Named { declaration, .. } = &ty.form
        {
            let cost = ty
                .field_bytes(self.builder.remaining_bytes())
                .map_err(|_| RuntimeError::InvalidKind)?
                .saturating_add(selected.name.len());
            if cost > self.builder.remaining_bytes() {
                self.omitted(OmissionCause::Limit)?;
                return Ok(None);
            }
            let mut key = declaration.clone();
            key.kind = SymbolKind::Case;
            key.name.push(selected.name.into());
            case = Some(PublicCaseIdentity {
                snapshot: ty.snapshot.clone(),
                key,
            });
        }
        let mut identity = None;
        for index in 0..self.visited_len {
            self.work(1)?;
            if self.visited[index] == (value, kind) {
                identity = Some(index);
                break;
            }
        }
        let identity = match identity {
            Some(index) => index,
            None => {
                if self.visited_len == MAX_FACTS {
                    self.omitted(OmissionCause::Limit)?;
                    return Ok(None);
                }
                let index = self.visited_len;
                self.visited[index] = (value, kind);
                self.visited_len += 1;
                index
            }
        };
        self.work(MAX_FACTS)?;
        let root = match self
            .builder
            .visit(
                identity as u64,
                depth,
                &FactValue::FailureReason {
                    type_identity: ty,
                    case_identity: case,
                },
                None,
            )
            .map_err(evidence_error)?
        {
            Visit::Fresh(index) => index,
            Visit::Shared(index) => return Ok(Some(index)),
            Visit::Omitted => return Ok(None),
        };
        if let Some(descriptor) = descriptor {
            self.details(value, kind, descriptor, root, depth)?;
        } else if termination.is_none() {
            self.omitted(OmissionCause::Protected)?;
        }
        Ok((root < self.builder.fact_count()).then_some(root))
    }
    fn context(&mut self, value: u64, kind: u32, depth: usize) -> Result<(), RuntimeError> {
        if self.builder.stopped() {
            return Ok(());
        }
        if let Some(ty) =
            self.identities
                .project(self.runtime, kind, self.context.snapshot, &mut self.builder)?
        {
            self.builder
                .context(
                    &ty,
                    self.context.operation,
                    ObservationOrigin::Caller,
                    self.context.declaration,
                )
                .map_err(evidence_error)?;
        }
        if !self.builder.stopped() {
            self.context_details(value, kind, depth)?;
        }
        Ok(())
    }
    pub(super) fn causal(
        &mut self,
        root: usize,
        value: u64,
        kind: u32,
        depth: usize,
    ) -> Result<(), RuntimeError> {
        if let Some(child) = self.reason(value, kind, depth + 1)?
            && root < self.builder.fact_count()
            && child != root
        {
            self.work(MAX_FACTS * rava_source::evidence::MAX_EDGES)?;
            self.builder.cause(root, child).map_err(evidence_error)?;
        }
        Ok(())
    }
    pub(super) fn concurrent(
        &mut self,
        value: u64,
        kind: u32,
        depth: usize,
    ) -> Result<(), RuntimeError> {
        let mark = self.related_len;
        if let Some(root_fact) = self.reason(value, kind, depth + 1)?
            && !self.builder.stopped()
        {
            self.builder
                .push(
                    &FactValue::RelatedFailure {
                        relation: FailureRelation::Concurrent,
                        root_fact,
                    },
                    None,
                    Knowledge::Established,
                )
                .map_err(evidence_error)?;
        }
        self.flush_related(mark)?;
        Ok(())
    }

    pub(super) fn defer_related(&mut self, work: RelatedWork) -> Result<(), RuntimeError> {
        if self.builder.stopped() {
            return Ok(());
        }
        self.work(1)?;
        if self.related_len == MAX_FACTS {
            return self.omitted(OmissionCause::Limit);
        }
        self.related[self.related_len] = Some(work);
        self.related_len += 1;
        Ok(())
    }

    fn flush_related(&mut self, mark: usize) -> Result<(), RuntimeError> {
        while self.related_len > mark && !self.builder.stopped() {
            self.work(self.related_len - mark)?;
            let work = self.related[mark].take().ok_or(RuntimeError::InvalidKind)?;
            self.related.copy_within(mark + 1..self.related_len, mark);
            self.related_len -= 1;
            self.related[self.related_len] = None;
            if work.settled {
                self.settled_failures(work.value, work.kind, work.depth)?;
            } else {
                self.indexed_failures(work.value, work.kind, work.depth)?;
            }
        }
        Ok(())
    }
}
