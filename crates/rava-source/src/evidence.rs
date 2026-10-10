//! Explicit, bounded projection of already observed library evidence.
//!
//! This module does not inspect arbitrary application values or perform I/O.
use crate::Span;
use crate::diagnostic::{Explanation, Fact, FactValue, Knowledge, Reason};
use std::cmp::Ordering;

pub const MAX_FACTS: usize = 64;
pub const MAX_EDGES: usize = 128;
pub const MAX_DEPTH: usize = 8;
pub const MAX_PARENTS: usize = 4;
pub const MAX_FIELD_BYTES: usize = 32 * 1024;
pub const MAX_TEXT_SCALARS: usize = 4096;
const OMITTED_FACT_SLOTS: usize = 3;
const MARKER_BYTES: usize = 192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceError {
    Invalid(&'static str),
    Limit,
    Allocation,
}

/// An exact Nat in its canonical wire representation. Construction bounds work
/// and allocation before copying; binary producers must check magnitude before
/// requesting a decimal expansion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Natural(String);
impl Natural {
    pub fn from_decimal(value: &str, limit: usize) -> Result<Self, EvidenceError> {
        if value.len() > limit.min(MAX_FIELD_BYTES) {
            return Err(EvidenceError::Limit);
        }
        if value.is_empty()
            || (value.len() > 1 && value.starts_with('0'))
            || !value.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(EvidenceError::Invalid("invalid canonical Nat"));
        }
        Ok(Self(copy_string(value)?))
    }
    pub fn from_u64(value: u64) -> Self {
        Self(value.to_string())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// Backing allocation retained by this exact decimal owner.
    pub fn allocation_bytes(&self) -> usize {
        self.0.capacity()
    }
    pub fn decimal_bytes(&self) -> usize {
        self.0.len()
    }
    pub fn compare(&self, other: &Self) -> Ordering {
        self.0
            .len()
            .cmp(&other.0.len())
            .then_with(|| self.0.cmp(&other.0))
    }
    pub fn is_sum_of(&self, left: &Self, right: &Self) -> bool {
        let mut a = left.0.bytes().rev();
        let mut b = right.0.bytes().rev();
        let mut total = self.0.bytes().rev();
        let mut carry = 0;
        loop {
            let x = a.next();
            let y = b.next();
            if x.is_none() && y.is_none() && carry == 0 {
                return total.next().is_none();
            }
            let sum = x.map_or(0, |n| n - b'0') + y.map_or(0, |n| n - b'0') + carry;
            if total.next() != Some(b'0' + sum % 10) {
                return false;
            }
            carry = sum / 10;
        }
    }
    fn add(&self, other: &Self, limit: usize) -> Result<Self, EvidenceError> {
        let maximum = self.0.len().max(other.0.len()).saturating_add(1);
        if maximum > limit {
            return Err(EvidenceError::Limit);
        }
        let mut result = Vec::new();
        result
            .try_reserve_exact(maximum)
            .map_err(|_| EvidenceError::Allocation)?;
        let mut a = self.0.bytes().rev();
        let mut b = other.0.bytes().rev();
        let mut carry = 0;
        loop {
            let x = a.next();
            let y = b.next();
            if x.is_none() && y.is_none() && carry == 0 {
                break;
            }
            let sum = x.map_or(0, |n| n - b'0') + y.map_or(0, |n| n - b'0') + carry;
            result.push(b'0' + sum % 10);
            carry = sum / 10;
        }
        result.reverse();
        Ok(Self(
            String::from_utf8(result).map_err(|_| EvidenceError::Invalid("Nat encoding"))?,
        ))
    }
}

macro_rules! named_enum {
    ($name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($variant),+ }
        impl $name {
            pub fn name(self) -> &'static str { match self { $(Self::$variant => $wire),+ } }
        }
    }
}
named_enum!(ObservationOrigin { Producer => "producer", Caller => "caller" });
named_enum!(ServiceProgress { NotSubmitted => "not_submitted", Rejected => "rejected", Acknowledged => "acknowledged", Unknown => "unknown" });
named_enum!(PersistenceProgress { Accepted => "accepted", Written => "written", Durable => "durable" });
named_enum!(PopulationExtent { Complete => "complete", Prefix => "prefix" });
named_enum!(FailureRelation { Cleanup => "cleanup", Concurrent => "concurrent" });
named_enum!(OmissionCause { Protected => "protected", Unavailable => "unavailable", Limit => "limit" });

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteProgress {
    NoWrite,
    PartialWrite { bytes: Natural },
    CommitUnknown,
}

fn copy_string(value: &str) -> Result<String, EvidenceError> {
    let mut output = String::new();
    output
        .try_reserve_exact(value.len())
        .map_err(|_| EvidenceError::Allocation)?;
    output.push_str(value);
    Ok(output)
}

/// Validate the semantic additions without changing legacy compiler budgets.
pub fn validate_fact(fact: &Fact, index: usize) -> Result<(), &'static str> {
    use FactValue::*;
    match &fact.value {
        FailureReason {
            type_identity,
            case_identity,
        } => {
            type_identity
                .validate()
                .map_err(|_| "invalid failure type identity")?;
            if let Some(case) = case_identity {
                case.validate()
                    .map_err(|_| "invalid failure case identity")?;
                let crate::identity::InlineType::Named { declaration, .. } = &type_identity.form
                else {
                    return Err("failure case has no public variant owner");
                };
                let variant_owner = declaration.kind == crate::identity::SymbolKind::Variant
                    || declaration.kind == crate::identity::SymbolKind::Builtin
                        && matches!(
                            declaration.module,
                            crate::identity::ModuleIdentity::Core { .. }
                        );
                if !variant_owner
                    || case.key.module != declaration.module
                    || case.key.name.len() != declaration.name.len() + 1
                    || !case.key.name.starts_with(&declaration.name)
                    || (case.snapshot.is_some() && case.snapshot != type_identity.snapshot)
                {
                    return Err("failure case and type identity disagree");
                }
            }
        }
        FailureContext {
            operation,
            context_type,
            ..
        } => {
            context_type
                .validate()
                .map_err(|_| "invalid context type identity")?;
            if let Some(operation) = operation {
                operation
                    .validate()
                    .map_err(|_| "invalid operation identity")?;
            }
        }
        ServiceProgress {
            state,
            receipt_present,
        } => {
            if (*state == crate::evidence::ServiceProgress::Acknowledged) != *receipt_present {
                return Err("service acknowledgement and receipt disagree");
            }
        }
        RuleResult {
            name, fingerprint, ..
        } => {
            if name.is_empty() || !crate::identity::valid_digest(fingerprint) {
                return Err("rule identity is absent");
            }
        }
        PopulationObservation {
            visited,
            satisfied,
            failed,
            extent,
            total,
        } => {
            if !visited.is_sum_of(satisfied, failed) {
                return Err("population counts disagree");
            }
            match extent {
                PopulationExtent::Complete if total.as_ref() != Some(visited) => {
                    return Err("complete observation requires exact total");
                }
                PopulationExtent::Prefix
                    if total.as_ref().is_some_and(|v| v.compare(visited).is_lt()) =>
                {
                    return Err("population prefix exceeds total");
                }
                _ => {}
            }
        }
        RelatedFailure { root_fact, .. } if *root_fact >= index => {
            return Err("related failure must refer to an earlier fact");
        }
        EvidenceOmitted {
            cause: OmissionCause::Protected,
            amount: Some(_),
        } => return Err("protected omission count must be absent"),
        _ => {}
    }
    if fact.clipped_fields.windows(2).any(|p| p[0] >= p[1]) {
        return Err("clipped fields must be sorted and unique");
    }
    for path in &fact.clipped_fields {
        if !is_free_text_path(&fact.value, path) {
            return Err("clipped field is not retained free text");
        }
    }
    Ok(())
}

// New identities, Nat values and rule names are atomic. Typed adapters can use
// these existing selected-text facts; all other fields remain atomic by default.
fn is_free_text_path(value: &FactValue, path: &str) -> bool {
    matches!(
        (value, path),
        (FactValue::External { .. }, "/detail")
            | (FactValue::Requirement { .. }, "/detail")
            | (FactValue::Document { .. }, "/context")
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visit {
    Fresh(usize),
    Shared(usize),
    Omitted,
}

/// Compiler-derived identities in the owning declaration's case order. Domain
/// adapters select a known case explicitly; this view performs no name inference.
#[derive(Clone, Copy)]
pub struct ReasonIdentity<'a> {
    pub ty: &'a crate::identity::PublicTypeIdentity,
    pub cases: &'a [crate::identity::PublicCaseIdentity],
}
impl ReasonIdentity<'_> {
    pub fn project_case(
        &self,
        builder: &mut EvidenceBuilder,
        index: usize,
        expected: &'static str,
        source: Option<Span>,
    ) -> Result<Option<usize>, EvidenceError> {
        if builder.stopped() {
            return Ok(None);
        }
        let Some(case) = self.cases.get(index) else {
            builder.omit(OmissionCause::Unavailable, None)?;
            return Ok(None);
        };
        if case.key.name.last().map(String::as_str) != Some(expected) {
            return Err(EvidenceError::Invalid(
                "typed reason case descriptor disagrees",
            ));
        }
        builder.reason(self.ty, Some(case), source)
    }
    pub fn project_record(
        &self,
        builder: &mut EvidenceBuilder,
        source: Option<Span>,
    ) -> Result<Option<usize>, EvidenceError> {
        if builder.stopped() {
            return Ok(None);
        }
        if !self.cases.is_empty() {
            return Err(EvidenceError::Invalid("record reason has case identities"));
        }
        builder.reason(self.ty, None, source)
    }
}

/// The optional count is supplied only for a complete public count. Protected
/// omissions always forget it; a single unknown component makes the sum unknown.
#[derive(Clone, Debug)]
struct Omission {
    cause: OmissionCause,
    amount: Option<Natural>,
}

pub struct EvidenceBuilder {
    explanation: Explanation,
    bytes: usize,
    costs: Vec<usize>,
    omissions: Vec<Omission>,
    visited: Vec<(u64, usize)>,
    notes: Vec<(String, bool)>,
}
impl EvidenceBuilder {
    pub fn new(reason: Reason) -> Result<Self, EvidenceError> {
        let mut explanation = Explanation::new(reason);
        explanation
            .facts
            .try_reserve_exact(MAX_FACTS)
            .map_err(|_| EvidenceError::Allocation)?;
        explanation
            .causes
            .try_reserve_exact(MAX_EDGES)
            .map_err(|_| EvidenceError::Allocation)?;
        let mut costs = Vec::new();
        costs
            .try_reserve_exact(MAX_FACTS)
            .map_err(|_| EvidenceError::Allocation)?;
        let mut omissions = Vec::new();
        omissions
            .try_reserve_exact(OMITTED_FACT_SLOTS)
            .map_err(|_| EvidenceError::Allocation)?;
        let mut visited = Vec::new();
        visited
            .try_reserve_exact(MAX_FACTS)
            .map_err(|_| EvidenceError::Allocation)?;
        Ok(Self {
            explanation,
            bytes: 0,
            costs,
            omissions,
            visited,
            notes: Vec::new(),
        })
    }
    pub fn source_presentation(&mut self, value: crate::diagnostic::SourcePresentation) {
        self.explanation.source_presentation = value;
    }
    pub fn remaining_bytes(&self) -> usize {
        MAX_FIELD_BYTES
            .saturating_sub(self.marker_bytes().max(MARKER_BYTES))
            .saturating_sub(self.bytes)
    }
    /// Admit explicitly selected diagnostic prose alongside its clipping flag.
    /// A streaming Text projector can report a stopped scalar prefix without
    /// examining the discarded suffix.
    pub fn presentation_note(
        &mut self,
        value: &str,
        clipped_prefix: bool,
    ) -> Result<(), EvidenceError> {
        if self.stopped() {
            return Ok(());
        }
        let Some(available) = self.remaining_bytes().checked_sub(5) else {
            return self.omit(OmissionCause::Limit, None);
        };
        let (retained, clipped_here) = clipped(value, available);
        let was_clipped = clipped_prefix || clipped_here;
        self.notes
            .try_reserve(1)
            .map_err(|_| EvidenceError::Allocation)?;
        self.notes.push((copy_string(retained)?, was_clipped));
        self.bytes += retained.len() + 5;
        if was_clipped {
            self.omit(OmissionCause::Limit, None)?;
        }
        Ok(())
    }
    fn marker_bytes(&self) -> usize {
        self.omissions
            .iter()
            .map(|o| o.cause.name().len() + o.amount.as_ref().map_or(0, Natural::decimal_bytes))
            .sum()
    }
    pub fn fact_count(&self) -> usize {
        self.explanation.facts.len()
    }
    /// The caller stops visiting optional payloads once any traversal/field
    /// limit has been reached. Other omission causes do not stop observation.
    pub fn stopped(&self) -> bool {
        self.omissions
            .iter()
            .any(|omission| omission.cause == OmissionCause::Limit)
    }
    pub fn omit(
        &mut self,
        cause: OmissionCause,
        amount: Option<Natural>,
    ) -> Result<(), EvidenceError> {
        let mut quantity_omitted = false;
        let amount = if cause == OmissionCause::Protected {
            None
        } else {
            amount
        };
        if let Some(old) = self.omissions.iter_mut().find(|o| o.cause == cause) {
            old.amount = match (&old.amount, amount) {
                (Some(a), Some(b)) => match a.add(&b, MAX_FIELD_BYTES) {
                    Ok(total) => Some(total),
                    Err(EvidenceError::Limit) => {
                        quantity_omitted = true;
                        None
                    }
                    Err(error) => return Err(error),
                },
                _ => None,
            };
        } else {
            self.omissions.push(Omission { cause, amount });
        }
        let keep = MAX_FACTS - OMITTED_FACT_SLOTS;
        if self.explanation.facts.len() > keep {
            let removed = self.explanation.facts.len() - keep;
            self.bytes -= self.costs[keep..].iter().sum::<usize>();
            self.costs.truncate(keep);
            self.explanation.facts.truncate(keep);
            self.explanation
                .causes
                .retain(|&(a, b)| a < keep && b < keep);
            self.visited.retain(|&(_, index)| index < keep);
            self.omit(
                OmissionCause::Limit,
                Some(Natural::from_u64(removed as u64)),
            )?;
        }
        if self.marker_bytes().saturating_add(self.bytes) > MAX_FIELD_BYTES {
            if let Some(omission) = self.omissions.iter_mut().find(|o| o.cause == cause) {
                omission.amount = None;
            }
            quantity_omitted = true;
        }
        if quantity_omitted {
            self.omit(OmissionCause::Limit, None)?;
        }
        Ok(())
    }
    /// Copy an explicitly public atomic name only after aggregate admission.
    pub fn public_name(
        &mut self,
        name: &str,
        namespace: &str,
        origin: Option<Span>,
    ) -> Result<Option<usize>, EvidenceError> {
        if self.stopped() {
            return Ok(None);
        }
        if name.len().saturating_add(namespace.len()) > self.remaining_bytes() {
            self.omit(OmissionCause::Limit, None)?;
            return Ok(None);
        }
        self.push(
            &FactValue::Name {
                spelling: copy_string(name)?,
                namespace: copy_string(namespace)?,
            },
            origin,
            Knowledge::Established,
        )
    }
    pub fn rule_result(
        &mut self,
        name: &str,
        fingerprint: &str,
        passed: bool,
        origin: Option<Span>,
    ) -> Result<Option<usize>, EvidenceError> {
        if self.stopped() {
            return Ok(None);
        }
        if name.len().saturating_add(fingerprint.len()) > self.remaining_bytes() {
            self.omit(OmissionCause::Limit, None)?;
            return Ok(None);
        }
        self.push(
            &FactValue::RuleResult {
                name: copy_string(name)?,
                fingerprint: copy_string(fingerprint)?,
                passed,
            },
            origin,
            Knowledge::Established,
        )
    }
    pub fn reason(
        &mut self,
        ty: &crate::identity::PublicTypeIdentity,
        case: Option<&crate::identity::PublicCaseIdentity>,
        origin: Option<Span>,
    ) -> Result<Option<usize>, EvidenceError> {
        if self.stopped() {
            return Ok(None);
        }
        let limit = self.remaining_bytes();
        let type_bytes = identity_bytes(ty.field_bytes(limit), limit)?;
        let case_bytes =
            case.map_or(Ok(0), |case| identity_bytes(case.field_bytes(limit), limit))?;
        if type_bytes.saturating_add(case_bytes) > limit {
            self.omit(OmissionCause::Limit, None)?;
            return Ok(None);
        }
        self.push(
            &FactValue::FailureReason {
                type_identity: ty.clone(),
                case_identity: case.cloned(),
            },
            origin,
            Knowledge::Established,
        )
    }
    pub fn context(
        &mut self,
        context_type: &crate::identity::PublicTypeIdentity,
        operation: Option<&crate::identity::PublicOperationIdentity>,
        observation: ObservationOrigin,
        source: Option<Span>,
    ) -> Result<Option<usize>, EvidenceError> {
        if self.stopped() {
            return Ok(None);
        }
        let limit = self.remaining_bytes();
        let type_bytes = identity_bytes(context_type.field_bytes(limit), limit)?;
        let operation_bytes = operation.map_or(Ok(0), |operation| {
            identity_bytes(operation.field_bytes(limit), limit)
        })?;
        if type_bytes
            .saturating_add(operation_bytes)
            .saturating_add(observation.name().len())
            > limit
        {
            self.omit(OmissionCause::Limit, None)?;
            return Ok(None);
        }
        self.push(
            &FactValue::FailureContext {
                context_type: context_type.clone(),
                operation: operation.cloned(),
                origin: observation,
            },
            source,
            Knowledge::Established,
        )
    }
    /// `value` is borrowed from observed state. Admission precedes copying.
    pub fn push(
        &mut self,
        value: &FactValue,
        origin: Option<Span>,
        knowledge: Knowledge,
    ) -> Result<Option<usize>, EvidenceError> {
        if self.stopped() {
            self.omit(OmissionCause::Limit, None)?;
            return Ok(None);
        }
        let cap = if self.omissions.is_empty() {
            MAX_FACTS
        } else {
            MAX_FACTS - OMITTED_FACT_SLOTS
        };
        if self.explanation.facts.len() >= cap {
            self.omit(OmissionCause::Limit, None)?;
            return Ok(None);
        }
        let Some((value, cost, clipped_fields)) = prepare(value, self.remaining_bytes())? else {
            self.omit(OmissionCause::Limit, None)?;
            return Ok(None);
        };
        if !clipped_fields.is_empty() {
            self.omit(OmissionCause::Limit, None)?;
            if self.fact_count() >= MAX_FACTS - OMITTED_FACT_SLOTS {
                return Ok(None);
            }
        }
        let index = self.fact_count();
        let fact = Fact {
            value,
            origin,
            knowledge,
            clipped_fields,
        };
        validate_fact(&fact, index).map_err(EvidenceError::Invalid)?;
        self.bytes += cost;
        self.costs.push(cost);
        self.explanation.facts.push(fact);
        Ok(Some(index))
    }
    /// Start a typed node once. A repeated producer identity reuses its fact.
    /// Callers stop traversal on Omitted and never count its discarded suffix.
    pub fn visit(
        &mut self,
        identity: u64,
        depth: usize,
        value: &FactValue,
        origin: Option<Span>,
    ) -> Result<Visit, EvidenceError> {
        if depth == 0 {
            return Err(EvidenceError::Invalid("root depth is one"));
        }
        if depth > MAX_DEPTH {
            self.omit(OmissionCause::Limit, None)?;
            return Ok(Visit::Omitted);
        }
        if let Some(&(_, index)) = self.visited.iter().find(|&&(id, _)| id == identity) {
            return Ok(Visit::Shared(index));
        }
        let Some(index) = self.push(value, origin, Knowledge::Established)? else {
            return Ok(Visit::Omitted);
        };
        self.visited.push((identity, index));
        Ok(Visit::Fresh(index))
    }
    pub fn cause(&mut self, fact: usize, cause: usize) -> Result<bool, EvidenceError> {
        if fact >= self.fact_count() || cause >= self.fact_count() || fact == cause {
            return Err(EvidenceError::Invalid("invalid causal reference"));
        }
        if self.explanation.causes.contains(&(fact, cause)) {
            return Ok(true);
        }
        if self.explanation.causes.len() == MAX_EDGES
            || self
                .explanation
                .causes
                .iter()
                .filter(|&&(f, _)| f == fact)
                .count()
                == MAX_PARENTS
        {
            self.omit(OmissionCause::Limit, None)?;
            return Ok(false);
        }
        // Fixed-size traversal checks cycles without allocating another graph.
        let mut seen = [false; MAX_FACTS];
        let mut pending = [0; MAX_FACTS];
        pending[0] = cause;
        let mut count = 1;
        seen[cause] = true;
        while count > 0 {
            count -= 1;
            let node = pending[count];
            if node == fact {
                return Err(EvidenceError::Invalid("causal references contain a cycle"));
            }
            for &(child, parent) in &self.explanation.causes {
                if child == node && !seen[parent] {
                    seen[parent] = true;
                    pending[count] = parent;
                    count += 1;
                }
            }
        }
        self.explanation.causes.push((fact, cause));
        let mut depths = [0; MAX_FACTS];
        if (0..self.fact_count())
            .any(|node| causal_depth(node, &self.explanation.causes, &mut depths) > MAX_DEPTH)
        {
            self.explanation.causes.pop();
            self.omit(OmissionCause::Limit, None)?;
            return Ok(false);
        }
        Ok(true)
    }
    pub fn finish(mut self) -> Result<Explanation, EvidenceError> {
        if !self.notes.is_empty() {
            return Err(EvidenceError::Invalid(
                "selected presentation notes require a diagnostic",
            ));
        }
        for cause in [
            OmissionCause::Protected,
            OmissionCause::Unavailable,
            OmissionCause::Limit,
        ] {
            if let Some(at) = self.omissions.iter().position(|o| o.cause == cause) {
                let omission = self.omissions.remove(at);
                self.explanation.fact(
                    FactValue::EvidenceOmitted {
                        cause,
                        amount: omission.amount,
                    },
                    None,
                );
            }
        }
        self.explanation
            .validate()
            .map_err(EvidenceError::Invalid)?;
        Ok(self.explanation)
    }

    /// Finalize one sanitized object for every sink. Notes are visited only
    /// while their text and clipping flag fit the remaining shared field budget.
    pub fn finish_diagnostic<'a>(
        mut self,
        code: &'static str,
        message: &str,
        notes: impl IntoIterator<Item = &'a str>,
    ) -> Result<crate::Diagnostic, EvidenceError> {
        let (message, message_clipped) = clipped(message, self.remaining_bytes());
        let mut diagnostic = crate::Diagnostic::error(code, copy_string(message)?);
        self.bytes += message.len();
        diagnostic.presentation_clipping.message = message_clipped;
        if message_clipped {
            self.omit(OmissionCause::Limit, None)?;
        }
        for (note, was_clipped) in std::mem::take(&mut self.notes) {
            diagnostic
                .notes
                .try_reserve(1)
                .map_err(|_| EvidenceError::Allocation)?;
            diagnostic
                .presentation_clipping
                .notes
                .try_reserve(1)
                .map_err(|_| EvidenceError::Allocation)?;
            diagnostic.notes.push(note);
            diagnostic.presentation_clipping.notes.push(was_clipped);
        }
        for note in notes {
            // Boolean encodings also consume the field budget. Charging the
            // larger spelling bounds empty-note lists before vector growth.
            let Some(available) = self.remaining_bytes().checked_sub(5) else {
                self.omit(OmissionCause::Limit, None)?;
                break;
            };
            let (note, was_clipped) = clipped(note, available);
            diagnostic
                .notes
                .try_reserve(1)
                .map_err(|_| EvidenceError::Allocation)?;
            diagnostic
                .presentation_clipping
                .notes
                .try_reserve(1)
                .map_err(|_| EvidenceError::Allocation)?;
            diagnostic.notes.push(copy_string(note)?);
            diagnostic.presentation_clipping.notes.push(was_clipped);
            self.bytes += note.len() + 5;
            if was_clipped {
                self.omit(OmissionCause::Limit, None)?;
                break;
            }
        }
        Ok(diagnostic.explained(self.finish()?))
    }
}

fn causal_depth(node: usize, edges: &[(usize, usize)], depths: &mut [usize; MAX_FACTS]) -> usize {
    if depths[node] != 0 {
        return depths[node];
    }
    let mut depth = 1;
    for &(fact, cause) in edges {
        if fact == node {
            depth = depth.max(1 + causal_depth(cause, edges, depths));
        }
    }
    depths[node] = depth;
    depth
}

fn clipped(value: &str, bytes: usize) -> (&str, bool) {
    let mut end = 0;
    for (count, (at, ch)) in value.char_indices().enumerate() {
        let next = at + ch.len_utf8();
        if count == MAX_TEXT_SCALARS || next > bytes {
            return (&value[..end], true);
        }
        end = next;
    }
    (value, false)
}

fn prepare(
    value: &FactValue,
    limit: usize,
) -> Result<Option<(FactValue, usize, Vec<String>)>, EvidenceError> {
    use FactValue::*;
    // Only fields selected by a typed projector reach this builder. Most facts
    // are atomic; the three selected prose fields below permit scalar clipping.
    let (atomic, prose) = match value {
        External { operation, detail } => (operation.len(), Some((detail.as_str(), "/detail"))),
        Requirement { rule, detail } => (rule.len(), Some((detail.as_str(), "/detail"))),
        Document { format, context } => (format.len(), Some((context.as_str(), "/context"))),
        _ => (field_bytes(value, limit)?, None),
    };
    if atomic > limit {
        return Ok(None);
    }
    let mut paths = Vec::new();
    let mut cost = atomic;
    let owned = if let Some((text, path)) = prose {
        let (mut prefix, was_clipped) = clipped(text, limit - atomic);
        if was_clipped {
            if atomic.saturating_add(path.len()) > limit {
                return Ok(None);
            }
            prefix = clipped(text, limit - atomic - path.len()).0;
            cost += path.len();
            paths
                .try_reserve_exact(1)
                .map_err(|_| EvidenceError::Allocation)?;
            paths.push(copy_string(path)?);
        }
        cost += prefix.len();
        match value {
            External { operation, .. } => External {
                operation: copy_string(operation)?,
                detail: copy_string(prefix)?,
            },
            Requirement { rule, .. } => Requirement {
                rule: copy_string(rule)?,
                detail: copy_string(prefix)?,
            },
            Document { format, .. } => Document {
                format: copy_string(format)?,
                context: copy_string(prefix)?,
            },
            _ => return Err(EvidenceError::Invalid("free text kind")),
        }
    } else {
        value.clone()
    };
    Ok(Some((owned, cost, paths)))
}

/// Bounded size walk. No field content is cloned or decimal-expanded here.
fn identity_bytes(
    result: Result<usize, crate::identity::IdentityError>,
    limit: usize,
) -> Result<usize, EvidenceError> {
    match result {
        Ok(bytes) => Ok(bytes),
        Err(crate::identity::IdentityError::Limit) => Ok(limit.saturating_add(1)),
        Err(_) => Err(EvidenceError::Invalid("invalid evidence identity")),
    }
}

fn field_bytes(value: &FactValue, limit: usize) -> Result<usize, EvidenceError> {
    use FactValue::*;
    let mut total = 0usize;
    let mut add = |bytes: usize| {
        total = total.saturating_add(bytes);
    };
    match value {
        FailureReason {
            type_identity,
            case_identity,
        } => {
            add(identity_bytes(type_identity.field_bytes(limit), limit)?);
            if let Some(case) = case_identity {
                add(identity_bytes(case.field_bytes(limit), limit)?);
            }
        }
        FailureContext {
            operation,
            origin,
            context_type,
        } => {
            add(origin.name().len());
            add(identity_bytes(context_type.field_bytes(limit), limit)?);
            if let Some(operation) = operation {
                add(identity_bytes(operation.field_bytes(limit), limit)?);
            }
        }
        WriteProgress { state } => match state {
            crate::evidence::WriteProgress::NoWrite => add(8),
            crate::evidence::WriteProgress::CommitUnknown => add(14),
            crate::evidence::WriteProgress::PartialWrite { bytes } => {
                add(13);
                add(bytes.decimal_bytes());
            }
        },
        ServiceProgress { state, .. } => add(state.name().len()),
        PersistenceProgress { completed } => add(completed.name().len()),
        RuleResult {
            name, fingerprint, ..
        } => {
            add(name.len());
            add(fingerprint.len());
        }
        PopulationObservation {
            visited,
            satisfied,
            failed,
            total,
            extent,
        } => {
            add(visited.decimal_bytes());
            add(satisfied.decimal_bytes());
            add(failed.decimal_bytes());
            add(extent.name().len());
            if let Some(total) = total {
                add(total.decimal_bytes());
            }
        }
        RelatedFailure { relation, .. } => {
            add(relation.name().len());
            add(2);
        }
        EvidenceOmitted { .. } => {
            return Err(EvidenceError::Invalid(
                "omission markers are finalized by the builder",
            ));
        }
        Operation(s) | ActualType(s) => add(s.len()),
        Name {
            spelling,
            namespace,
        } => {
            add(spelling.len());
            add(namespace.len());
        }
        Bounds {
            domain,
            minimum,
            maximum,
            observed,
        } => {
            add(domain.len());
            add(observed.len());
            if let Some(s) = minimum {
                add(s.len());
            }
            if let Some(s) = maximum {
                add(s.len());
            }
        }
        External { operation, detail } => {
            add(operation.len());
            add(detail.len());
        }
        Requirement { rule, detail } => {
            add(rule.len());
            add(detail.len());
        }
        Document { format, context } => {
            add(format.len());
            add(context.len());
        }
        _ => {
            return Err(EvidenceError::Invalid(
                "fact has no registered library disclosure schema",
            ));
        }
    }
    Ok(total)
}

/// Recheck a retained library fact at a transport boundary using the producer's
/// same field accounting. Existing compiler-only facts keep their own budgets.
pub fn retained_fact_bytes(fact: &Fact, limit: usize) -> Result<usize, EvidenceError> {
    let bytes = field_bytes(&fact.value, limit)?;
    let paths = fact.clipped_fields.iter().try_fold(0usize, |total, path| {
        total.checked_add(path.len()).ok_or(EvidenceError::Limit)
    })?;
    let text = match &fact.value {
        FactValue::External { detail, .. } | FactValue::Requirement { detail, .. } => Some(detail),
        FactValue::Document { context, .. } => Some(context),
        _ => None,
    };
    if text.is_some_and(|value| value.chars().nth(MAX_TEXT_SCALARS).is_some()) {
        return Err(EvidenceError::Limit);
    }
    bytes
        .checked_add(paths)
        .filter(|&n| n <= limit)
        .ok_or(EvidenceError::Limit)
}

/// Narrow an already sanitized explanation for an encoded transport limit.
/// Optional facts remain a prefix; required facts and the outer reason survive.
/// The same terminal omission order and reservation used by the builder apply.
pub fn narrow_retained(
    explanation: &mut Explanation,
    remove_fact: bool,
) -> Result<bool, EvidenceError> {
    if explanation.facts.len() > MAX_FACTS || explanation.causes.len() > MAX_EDGES {
        return Err(EvidenceError::Limit);
    }
    explanation.validate().map_err(EvidenceError::Invalid)?;
    let ordinary = explanation
        .facts
        .iter()
        .position(|f| matches!(f.value, FactValue::EvidenceOmitted { .. }))
        .unwrap_or(explanation.facts.len());
    let mut keep = ordinary.min(MAX_FACTS - OMITTED_FACT_SLOTS);
    let has_quantity = explanation.facts[ordinary..].iter().any(|f| {
        matches!(
            f.value,
            FactValue::EvidenceOmitted {
                amount: Some(_),
                ..
            }
        )
    });
    if remove_fact && keep == ordinary {
        if let Some(last) = keep.checked_sub(1) {
            let kind = explanation.facts[last].value.kind();
            if explanation.reason.definition().required.contains(&kind)
                && !explanation.facts[..last]
                    .iter()
                    .any(|f| f.value.kind() == kind)
            {
                if !has_quantity {
                    return Ok(false);
                }
            } else {
                keep = last;
            }
        } else if !has_quantity {
            return Ok(false);
        }
    }
    if explanation.reason.definition().required.iter().any(|kind| {
        !explanation.facts[..keep]
            .iter()
            .any(|f| f.value.kind() == *kind)
    }) {
        return Ok(false);
    }
    // Admit storage before taking existing marker values or truncating facts.
    explanation
        .facts
        .try_reserve(OMITTED_FACT_SLOTS)
        .map_err(|_| EvidenceError::Allocation)?;
    let mut protected = None;
    let mut unavailable = None;
    for fact in explanation.facts.drain(ordinary..) {
        match fact.value {
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Protected,
                amount,
            } => protected = Some(amount),
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Unavailable,
                ..
            } => unavailable = Some(None),
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Limit,
                ..
            } => {}
            _ => return Err(EvidenceError::Invalid("nonterminal omission")),
        }
    }
    explanation.facts.truncate(keep);
    explanation.causes.retain(|&(a, b)| a < keep && b < keep);
    explanation
        .proposals
        .retain(|p| p.evidence.iter().all(|&index| index < keep));
    for (cause, amount) in [
        (OmissionCause::Protected, protected),
        (OmissionCause::Unavailable, unavailable),
        (OmissionCause::Limit, Some(None)),
    ] {
        if let Some(amount) = amount {
            explanation.fact(FactValue::EvidenceOmitted { cause, amount }, None);
        }
    }
    explanation.validate().map_err(EvidenceError::Invalid)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{InlineType, ModuleIdentity, PublicTypeIdentity, SymbolKey, SymbolKind};
    fn builder() -> EvidenceBuilder {
        let mut b = EvidenceBuilder::new(Reason::RuntimeInvalidFunction).unwrap();
        b.push(
            &FactValue::Operation("test".into()),
            None,
            Knowledge::Established,
        )
        .unwrap();
        b
    }
    fn add(b: &mut EvidenceBuilder, count: usize) {
        for _ in 0..count {
            b.push(
                &FactValue::Operation("observed".into()),
                None,
                Knowledge::Established,
            )
            .unwrap();
        }
    }
    fn fact(value: FactValue) -> Fact {
        Fact {
            value,
            origin: None,
            knowledge: Knowledge::Established,
            clipped_fields: vec![],
        }
    }
    #[test]
    fn presentation_is_bounded_before_copying_and_keeps_explicit_flags() {
        let text = "é".repeat(MAX_TEXT_SCALARS + 1);
        let report = EvidenceBuilder::new(Reason::LibraryFailure)
            .unwrap()
            .finish_diagnostic("E_TEST", &text, ["a retained note"])
            .unwrap();
        assert_eq!(report.message.chars().count(), MAX_TEXT_SCALARS);
        assert!(report.presentation_clipping.message);
        assert_eq!(report.presentation_clipping.notes, [false]);
        assert_eq!(report.notes, ["a retained note"]);
        assert!(report.explanation.unwrap().facts.iter().any(|f| matches!(
            f.value,
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Limit,
                amount: None
            }
        )));

        let mut visited = 0;
        let notes = std::iter::repeat("").inspect(|_| visited += 1);
        let report = EvidenceBuilder::new(Reason::LibraryFailure)
            .unwrap()
            .finish_diagnostic("E_TEST", "Observed failure", notes)
            .unwrap();
        assert!(visited < MAX_FIELD_BYTES / 5 + 1);
        assert_eq!(report.notes.len(), report.presentation_clipping.notes.len());
        assert!(report.notes.iter().all(String::is_empty));
    }
    #[test]
    fn borrowed_helpers_omit_atomic_overflow_and_keep_unknown_operation_absent() {
        let identity = PublicTypeIdentity {
            snapshot: None,
            form: InlineType::Opaque { token: 0 },
        };
        let mut b = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        b.context(&identity, None, ObservationOrigin::Caller, None)
            .unwrap();
        assert!(
            b.public_name(&"x".repeat(MAX_FIELD_BYTES), "test", None)
                .unwrap()
                .is_none()
        );
        assert!(
            b.rule_result(&"x".repeat(MAX_FIELD_BYTES), &"a".repeat(64), false, None)
                .unwrap()
                .is_none()
        );
        let report = b.finish().unwrap();
        assert!(matches!(
            &report.facts[0].value,
            FactValue::FailureContext {
                operation: None,
                origin: ObservationOrigin::Caller,
                ..
            }
        ));
        assert_eq!(report.facts.len(), 2);
        assert!(matches!(
            report.facts[1].value,
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Limit,
                amount: None
            }
        ));
    }
    #[test]
    fn exact_natural_syntax_and_arithmetic_cross_machine_integer_sizes() {
        for text in ["", "00", "01", "+1", "-1", "1e3", "1.0", "１２"] {
            assert!(Natural::from_decimal(text, 100).is_err(), "{text}");
        }
        let huge = Natural::from_decimal("340282366920938463463374607431768211456", 100).unwrap();
        let almost = Natural::from_decimal("340282366920938463463374607431768211455", 100).unwrap();
        assert!(huge.is_sum_of(&almost, &Natural::from_u64(1)));
        assert!(!almost.is_sum_of(&huge, &Natural::from_u64(1)));
        assert!(Natural::from_u64(0).is_sum_of(&Natural::from_u64(0), &Natural::from_u64(0)));
        assert_eq!(
            Natural::from_decimal(&"9".repeat(1024), 16),
            Err(EvidenceError::Limit)
        );
    }
    #[test]
    fn all_fact_count_boundaries_preserve_root_and_stop_with_unknown_suffix() {
        for count in 61..=65 {
            let mut b = builder();
            add(&mut b, count - 1);
            let e = b.finish().unwrap();
            assert!(matches!(&e.facts[0].value, FactValue::Operation(s) if s == "test"));
            if count <= 64 {
                assert_eq!(e.facts.len(), count);
            } else {
                assert_eq!(e.facts.len(), 62);
                assert!(matches!(
                    e.facts.last().unwrap().value,
                    FactValue::EvidenceOmitted {
                        cause: OmissionCause::Limit,
                        amount: None
                    }
                ));
            }
        }
    }
    #[test]
    fn late_omission_keeps_three_causes_in_fixed_order_without_protected_counts() {
        let mut b = builder();
        add(&mut b, 63);
        b.omit(OmissionCause::Unavailable, Some(Natural::from_u64(2)))
            .unwrap();
        b.omit(OmissionCause::Protected, Some(Natural::from_u64(999)))
            .unwrap();
        let e = b.finish().unwrap();
        assert_eq!(e.facts.len(), 64);
        assert!(matches!(
            e.facts[61].value,
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Protected,
                amount: None
            }
        ));
        assert!(
            matches!(&e.facts[62].value, FactValue::EvidenceOmitted { cause: OmissionCause::Unavailable, amount: Some(n) } if n.as_str() == "2")
        );
        assert!(
            matches!(&e.facts[63].value, FactValue::EvidenceOmitted { cause: OmissionCause::Limit, amount: Some(n) } if n.as_str() == "3")
        );
    }
    #[test]
    fn unknown_component_cannot_become_an_exact_omission_count() {
        let mut b = builder();
        for amount in [Some(Natural::from_u64(3)), None, Some(Natural::from_u64(8))] {
            b.omit(OmissionCause::Unavailable, amount).unwrap();
        }
        let e = b.finish().unwrap();
        assert!(matches!(
            e.facts[1].value,
            FactValue::EvidenceOmitted { amount: None, .. }
        ));
    }
    #[test]
    fn trimming_removes_incident_edges_and_suffix_relations() {
        let mut b = builder();
        add(&mut b, 62);
        b.cause(0, 62).unwrap();
        b.push(
            &FactValue::RelatedFailure {
                relation: FailureRelation::Cleanup,
                root_fact: 62,
            },
            None,
            Knowledge::Established,
        )
        .unwrap();
        b.omit(OmissionCause::Protected, None).unwrap();
        let e = b.finish().unwrap();
        assert!(e.causes.is_empty());
        assert!(
            !e.facts
                .iter()
                .any(|f| matches!(f.value, FactValue::RelatedFailure { .. }))
        );
    }
    #[test]
    fn shared_nodes_depth_limits_and_causal_cycles_have_explicit_results() {
        let mut b = builder();
        let v = FactValue::Operation("cause".into());
        assert_eq!(b.visit(7, 2, &v, None).unwrap(), Visit::Fresh(1));
        assert_eq!(b.visit(7, 2, &v, None).unwrap(), Visit::Shared(1));
        assert_eq!(b.visit(9, 9, &v, None).unwrap(), Visit::Omitted);
        b.cause(0, 1).unwrap();
        assert_eq!(
            b.cause(1, 0),
            Err(EvidenceError::Invalid("causal references contain a cycle"))
        );
        b.finish().unwrap();
    }
    #[test]
    fn free_text_clips_at_scalar_boundary_with_exact_field_path() {
        let mut b = builder();
        b.push(
            &FactValue::External {
                operation: "write".into(),
                detail: "🌱".repeat(4097),
            },
            None,
            Knowledge::Established,
        )
        .unwrap();
        let e = b.finish().unwrap();
        let f = &e.facts[1];
        assert_eq!(f.clipped_fields, ["/detail"]);
        assert!(
            matches!(&f.value, FactValue::External { detail, .. } if detail.chars().count() == 4096 && detail.len() == 16384)
        );
        assert!(matches!(
            e.facts.last().unwrap().value,
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Limit,
                ..
            }
        ));
    }
    #[test]
    fn oversized_identity_is_omitted_atomically() {
        let mut b = builder();
        let identity = PublicTypeIdentity {
            snapshot: None,
            form: InlineType::Named {
                declaration: SymbolKey {
                    module: ModuleIdentity::Core {
                        catalog_digest: "a".repeat(64),
                    },
                    kind: SymbolKind::Builtin,
                    name: vec!["X".repeat(MAX_FIELD_BYTES)],
                },
                arguments: vec![],
                opaque: false,
            },
        };
        assert_eq!(
            b.push(
                &FactValue::FailureReason {
                    type_identity: identity,
                    case_identity: None
                },
                None,
                Knowledge::Established
            )
            .unwrap(),
            None
        );
        let e = b.finish().unwrap();
        assert_eq!(e.facts.len(), 2);
        assert!(e.facts.iter().all(|f| f.clipped_fields.is_empty()));
    }
    #[test]
    fn commitment_population_and_related_invariants_cannot_promote_uncertainty() {
        let acknowledged = FactValue::ServiceProgress {
            state: ServiceProgress::Acknowledged,
            receipt_present: false,
        };
        assert_eq!(
            validate_fact(&fact(acknowledged), 0),
            Err("service acknowledgement and receipt disagree")
        );
        let population = |total, extent| FactValue::PopulationObservation {
            visited: Natural::from_u64(3),
            satisfied: Natural::from_u64(2),
            failed: Natural::from_u64(1),
            extent,
            total,
        };
        assert!(validate_fact(&fact(population(None, PopulationExtent::Prefix)), 0).is_ok());
        assert!(validate_fact(&fact(population(None, PopulationExtent::Complete)), 0).is_err());
        assert!(
            validate_fact(
                &fact(population(
                    Some(Natural::from_u64(2)),
                    PopulationExtent::Prefix
                )),
                0
            )
            .is_err()
        );
        assert!(
            validate_fact(
                &fact(population(
                    Some(Natural::from_u64(3)),
                    PopulationExtent::Complete
                )),
                0
            )
            .is_ok()
        );
        assert!(
            validate_fact(
                &fact(FactValue::RelatedFailure {
                    relation: FailureRelation::Concurrent,
                    root_fact: 0
                }),
                0
            )
            .is_err()
        );
    }
    #[test]
    fn graph_depth_is_checked_even_when_a_caller_reuses_shallow_nodes() {
        let mut b = builder();
        add(&mut b, 8);
        for index in 0..7 {
            assert!(b.cause(index, index + 1).unwrap());
        }
        assert!(!b.cause(7, 8).unwrap());
        let e = b.finish().unwrap();
        assert_eq!(e.causes.len(), 7);
        assert!(matches!(
            e.facts.last().unwrap().value,
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Limit,
                ..
            }
        ));
    }
    #[test]
    fn atomic_field_admission_and_clipped_path_metadata_share_the_byte_budget() {
        let mut b = builder();
        let almost = "x".repeat(b.remaining_bytes() - 10);
        b.push(&FactValue::Operation(almost), None, Knowledge::Established)
            .unwrap();
        b.push(
            &FactValue::External {
                operation: "op".into(),
                detail: "🌱".repeat(10),
            },
            None,
            Knowledge::Established,
        )
        .unwrap();
        assert!(b.remaining_bytes() <= 1);
        let e = b.finish().unwrap();
        assert!(
            matches!(&e.facts[2].value, FactValue::External { detail, .. } if detail.is_empty())
        );
        assert_eq!(e.facts[2].clipped_fields, ["/detail"]);
    }
    #[test]
    fn omission_quantities_share_remaining_budget_and_record_limit_when_omitted() {
        let mut b = builder();
        let exact = Natural::from_decimal(&"9".repeat(100), 100).unwrap();
        b.omit(OmissionCause::Unavailable, Some(exact.clone()))
            .unwrap();
        let e = b.finish().unwrap();
        assert!(
            matches!(&e.facts[1].value, FactValue::EvidenceOmitted { amount: Some(n), .. } if *n == exact)
        );
        let mut b = builder();
        let huge = Natural::from_decimal(&"9".repeat(MAX_FIELD_BYTES), MAX_FIELD_BYTES).unwrap();
        b.omit(OmissionCause::Unavailable, Some(huge)).unwrap();
        let e = b.finish().unwrap();
        assert_eq!(e.facts.len(), 3);
        assert!(matches!(
            e.facts[1].value,
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Unavailable,
                amount: None
            }
        ));
        assert!(matches!(
            e.facts[2].value,
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Limit,
                amount: None
            }
        ));
    }
    #[test]
    fn numeric_and_identity_fields_cannot_claim_prose_clipping() {
        let mut f = fact(FactValue::WriteProgress {
            state: WriteProgress::PartialWrite {
                bytes: Natural::from_u64(10),
            },
        });
        f.clipped_fields = vec!["/state/bytes".into()];
        assert!(validate_fact(&f, 0).is_err());
    }
    #[test]
    fn core_builtin_case_owners_preserve_the_exact_module_and_owner_binding() {
        use crate::identity::{
            InlineType, ModuleIdentity, PublicCaseIdentity, PublicTypeIdentity, SymbolKey,
            SymbolKind,
        };
        let key = SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: "a".repeat(64),
            },
            kind: SymbolKind::Builtin,
            name: vec!["ArithmeticIssue".into()],
        };
        let mut ty = PublicTypeIdentity {
            snapshot: None,
            form: InlineType::Named {
                declaration: key.clone(),
                arguments: vec![],
                opaque: false,
            },
        };
        let mut case = PublicCaseIdentity {
            snapshot: None,
            key: SymbolKey {
                kind: SymbolKind::Case,
                name: vec!["ArithmeticIssue".into(), "DivisionByZero".into()],
                ..key
            },
        };
        let check = |ty: &PublicTypeIdentity, case: &PublicCaseIdentity| {
            validate_fact(
                &fact(FactValue::FailureReason {
                    type_identity: ty.clone(),
                    case_identity: Some(case.clone()),
                }),
                0,
            )
        };
        assert!(check(&ty, &case).is_ok());
        case.key.name[0] = "RangeIssue".into();
        assert!(check(&ty, &case).is_err());
        case.key.name[0] = "ArithmeticIssue".into();
        for module in [
            ModuleIdentity::Project {
                domain: "App".into(),
            },
            ModuleIdentity::Standard {
                bundle_digest: "b".repeat(64),
                domain: "Rava.Arguments".into(),
            },
        ] {
            if let InlineType::Named { declaration, .. } = &mut ty.form {
                declaration.module = module.clone();
            }
            case.key.module = module;
            assert!(check(&ty, &case).is_err());
        }
    }
    #[test]
    fn selected_notes_share_the_field_budget_and_preserve_prefix_clipping() {
        let mut builder = EvidenceBuilder::new(Reason::TestRuleViolation).unwrap();
        builder.presentation_note(&"😀".repeat(4096), true).unwrap();
        assert!(builder.stopped());
        builder
            .presentation_note("discarded optional explanation", false)
            .unwrap();
        let diagnostic = builder
            .finish_diagnostic("E_TEST", "Rule failed.", std::iter::empty())
            .unwrap();
        assert_eq!(diagnostic.notes, ["😀".repeat(4096)]);
        assert_eq!(diagnostic.presentation_clipping.notes, [true]);
        assert!(
            diagnostic
                .explanation
                .unwrap()
                .facts
                .iter()
                .any(|f| matches!(
                    f.value,
                    FactValue::EvidenceOmitted {
                        cause: OmissionCause::Limit,
                        ..
                    }
                ))
        );
        let mut builder = EvidenceBuilder::new(Reason::TestConcerns).unwrap();
        builder
            .presentation_note("retained explanation", false)
            .unwrap();
        assert!(builder.finish().is_err());
    }
}
