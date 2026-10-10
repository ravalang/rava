//! Indexed task failures remain independent retained outcomes.
use super::{
    evidence_error,
    families::Carrier,
    managed::{Projector, RelatedWork},
};
use crate::RuntimeError;
use rava_source::evidence::OmissionCause;

impl Projector<'_, '_> {
    pub(super) fn indexed_failures(
        &mut self,
        mut cursor: u64,
        list: u32,
        depth: usize,
    ) -> Result<(), RuntimeError> {
        let (link, indexed) = self.runtime.list_shape(list)?;
        self.carrier(indexed, Carrier::Indexed)?;
        while !self.builder.stopped() {
            self.work(1)?;
            let node = self.runtime.variant(cursor, list)?;
            if node.case == 0 {
                break;
            }
            let pair = node.payload.ok_or(RuntimeError::InvalidKind)?;
            let value = self.runtime.rf(pair, link, 0)?;
            let (index, index_kind) = self.field(value, indexed, 0)?;
            if !self.quantity("failure index", index, index_kind)? {
                break;
            }
            let (value, kind) = self.field(value, indexed, 1)?;
            self.concurrent(value, kind, depth)?;
            if self.builder.stopped() {
                break;
            }
            cursor = self.runtime.rf(pair, link, 1)?;
        }
        Ok(())
    }
    pub(super) fn settled_failures(
        &mut self,
        mut cursor: u64,
        list: u32,
        depth: usize,
    ) -> Result<(), RuntimeError> {
        let (link, indexed) = self.runtime.list_shape(list)?;
        self.carrier(indexed, Carrier::Indexed)?;
        while !self.builder.stopped() {
            self.work(1)?;
            let node = self.runtime.variant(cursor, list)?;
            if node.case == 0 {
                break;
            }
            let pair = node.payload.ok_or(RuntimeError::InvalidKind)?;
            let item = self.runtime.rf(pair, link, 0)?;
            let (index, index_kind) = self.field(item, indexed, 0)?;
            if !self.quantity("settled task index", index, index_kind)? {
                break;
            }
            let (outcome, outcome_kind) = self.field(item, indexed, 1)?;
            if self.runtime.role(outcome_kind) != 2 {
                return Err(RuntimeError::InvalidKind);
            }
            let (failure, failure_kind, case) = self
                .payload(outcome, outcome_kind)?
                .ok_or(RuntimeError::InvalidKind)?;
            match case {
                0 => self.omitted(OmissionCause::Protected)?,
                1 => self.concurrent(failure, failure_kind, depth)?,
                _ => return Err(RuntimeError::InvalidKind),
            }
            if self.builder.stopped() {
                break;
            }
            cursor = self.runtime.rf(pair, link, 1)?;
        }
        if self.builder.stopped() {
            return Ok(());
        }
        Ok(())
    }
    pub(super) fn batch_progress(
        &mut self,
        value: u64,
        kind: u32,
        depth: usize,
    ) -> Result<(), RuntimeError> {
        if self.builder.stopped() {
            return Ok(());
        }
        self.carrier(kind, Carrier::PartialBatch)?;
        let (total, total_kind) = self.field(value, kind, 0)?;
        if !self.quantity("task total", total, total_kind)? {
            return Ok(());
        }
        let (cursor, list) = self.field(value, kind, 1)?;
        self.defer_related(RelatedWork {
            value: cursor,
            kind: list,
            depth,
            settled: true,
        })?;
        if self.builder.stopped() {
            return Ok(());
        }
        let (mut cursor, list) = self.field(value, kind, 2)?;
        let (link, index_kind) = self.runtime.list_shape(list)?;
        while !self.builder.stopped() {
            self.work(1)?;
            let node = self.runtime.variant(cursor, list)?;
            if node.case == 0 {
                break;
            }
            let pair = node.payload.ok_or(RuntimeError::InvalidKind)?;
            let index = self.runtime.rf(pair, link, 0)?;
            if !self.quantity("unstarted task index", index, index_kind)? {
                break;
            }
            cursor = self.runtime.rf(pair, link, 1)?;
        }
        if self.builder.stopped() {
            return Ok(());
        }
        let (mut cursor, list) = self.field(value, kind, 3)?;
        let (link, interruption_kind) = self.runtime.list_shape(list)?;
        self.carrier(interruption_kind, Carrier::TaskInterruption)?;
        while !self.builder.stopped() {
            self.work(1)?;
            let node = self.runtime.variant(cursor, list)?;
            if node.case == 0 {
                break;
            }
            let pair = node.payload.ok_or(RuntimeError::InvalidKind)?;
            let interruption = self.runtime.rf(pair, link, 0)?;
            let (index, index_kind) = self.field(interruption, interruption_kind, 0)?;
            if !self.quantity("interrupted task index", index, index_kind)? {
                break;
            }
            self.omitted(OmissionCause::Protected)?;
            if self.builder.stopped() {
                break;
            }
            let (commitment, commitment_kind) = self.field(interruption, interruption_kind, 2)?;
            self.service_progress(commitment, commitment_kind)?;
            if self.builder.stopped() {
                break;
            }
            let (acknowledged, acknowledgement_kind) =
                self.field(interruption, interruption_kind, 3)?;
            if acknowledgement_kind != 1 || acknowledged > 1 {
                return Err(RuntimeError::InvalidKind);
            }
            self.builder
                .public_name(
                    if acknowledged == 1 {
                        "acknowledged"
                    } else {
                        "not acknowledged"
                    },
                    "task cancellation",
                    None,
                )
                .map_err(evidence_error)?;
            if self.builder.stopped() {
                break;
            }
            cursor = self.runtime.rf(pair, link, 1)?;
        }
        // Event history and unselected application data are not traversed.
        if !self.builder.stopped() {
            self.omitted(OmissionCause::Protected)?;
        }
        Ok(())
    }
}
