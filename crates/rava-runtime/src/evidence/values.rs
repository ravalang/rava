//! Admission and selected scalar observations for managed evidence.
use super::families::Carrier;
use super::{evidence_error, managed::Projector};
use crate::RuntimeError;
use num_bigint::BigInt;
use num_traits::Signed;
use rava_source::{
    diagnostic::{FactValue, Knowledge},
    evidence::{Natural, OmissionCause, ServiceProgress, WriteProgress},
};

impl Projector<'_, '_> {
    pub(super) fn natural(
        &mut self,
        value: u64,
        kind: u32,
        limit: usize,
    ) -> Result<Option<Natural>, RuntimeError> {
        self.work(1)?;
        if !matches!(self.runtime.role(kind), 6..=8) {
            return Err(RuntimeError::InvalidKind);
        }
        let (natural, natural_kind) = if self.runtime.role(kind) == 6 {
            (value, kind)
        } else {
            self.work(1)?;
            let natural_kind = self.runtime.field_kind(kind, 0)?;
            if self.runtime.role(natural_kind) != 6 {
                return Err(RuntimeError::InvalidKind);
            }
            (self.runtime.rf(value, kind, 0)?, natural_kind)
        };
        let handle = self.runtime.rf(natural, natural_kind, 0)?;
        let number = self.runtime.get(handle)?;
        if number.is_negative() {
            return Err(RuntimeError::InvalidKind);
        }
        let bits = number.bits() as usize;
        // Lower and upper rational bounds enclose log10(2). A quantity clearly
        // outside the field allowance is omitted before decimal expansion.
        let lower = bits.saturating_sub(1).saturating_mul(30102) / 100000 + 1;
        let upper = bits.saturating_mul(30103) / 100000 + 1;
        if limit == 0 || lower > limit {
            self.omitted(OmissionCause::Limit)?;
            return Ok(None);
        }
        self.work(bits.saturating_mul(bits.div_ceil(64)).max(1))?;
        let prior = self.runtime.collection_temporary;
        let result = (|| {
            self.runtime
                .temporary(16, upper.min(limit + 1).saturating_add(32))?;
            let number = self.runtime.get(handle)?;
            if upper > limit && number >= &BigInt::from(10u8).pow(limit as u32) {
                return Ok(None);
            }
            let decimal = number.to_str_radix(10);
            Ok(Some(
                Natural::from_decimal(&decimal, limit).map_err(evidence_error)?,
            ))
        })();
        self.runtime.collection_temporary = prior;
        if matches!(result, Ok(None)) {
            self.omitted(OmissionCause::Limit)?;
        }
        result
    }
    pub(super) fn quantity(
        &mut self,
        domain: &'static str,
        value: u64,
        kind: u32,
    ) -> Result<bool, RuntimeError> {
        if self.builder.stopped() {
            return Ok(false);
        }
        let Some(number) = self.natural(
            value,
            kind,
            self.builder.remaining_bytes().saturating_sub(domain.len()),
        )?
        else {
            return Ok(false);
        };
        Ok(self
            .builder
            .push(
                &FactValue::Bounds {
                    domain: domain.into(),
                    minimum: None,
                    maximum: None,
                    observed: number.as_str().into(),
                },
                None,
                Knowledge::Established,
            )
            .map_err(evidence_error)?
            .is_some())
    }
    pub(super) fn write_progress(&mut self, value: u64, kind: u32) -> Result<(), RuntimeError> {
        if self.builder.stopped() {
            return Ok(());
        }
        self.carrier(kind, Carrier::WriteState)?;
        let state = match self.runtime.variant(value, kind)?.case {
            0 => WriteProgress::NoWrite,
            1 => {
                let (partial, partial_kind, _) = self
                    .payload(value, kind)?
                    .ok_or(RuntimeError::InvalidKind)?;
                self.carrier(partial_kind, Carrier::PartialWrite)?;
                let (bytes, bytes_kind) = self.field(partial, partial_kind, 0)?;
                let Some(bytes) =
                    self.natural(bytes, bytes_kind, self.builder.remaining_bytes())?
                else {
                    return Ok(());
                };
                WriteProgress::PartialWrite { bytes }
            }
            2 => WriteProgress::CommitUnknown,
            _ => return Err(RuntimeError::InvalidKind),
        };
        let partial = matches!(state, WriteProgress::PartialWrite { .. });
        self.builder
            .push(
                &FactValue::WriteProgress { state },
                None,
                Knowledge::Established,
            )
            .map_err(evidence_error)?;
        if partial && !self.builder.stopped() {
            self.omitted(OmissionCause::Protected)?;
        }
        Ok(())
    }
    pub(super) fn service_progress(&mut self, value: u64, kind: u32) -> Result<(), RuntimeError> {
        if self.builder.stopped() {
            return Ok(());
        }
        self.carrier(kind, Carrier::CommitState)?;
        let state = match self.runtime.variant(value, kind)?.case {
            0 => ServiceProgress::NotSubmitted,
            1 => ServiceProgress::Rejected,
            2 => ServiceProgress::Acknowledged,
            3 => ServiceProgress::Unknown,
            _ => return Err(RuntimeError::InvalidKind),
        };
        let receipt_present = state == ServiceProgress::Acknowledged;
        self.builder
            .push(
                &FactValue::ServiceProgress {
                    state,
                    receipt_present,
                },
                None,
                Knowledge::Established,
            )
            .map_err(evidence_error)?;
        if receipt_present && !self.builder.stopped() {
            self.omitted(OmissionCause::Protected)?;
        }
        Ok(())
    }
}
