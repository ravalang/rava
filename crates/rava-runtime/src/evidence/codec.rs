//! Managed Codec views admitted from the checked Standard declarations.
use super::{evidence_error, families::Carrier, managed::Projector};
use crate::{
    RuntimeError,
    codec_evidence::{self, FieldIssue, NodeKind, PathSegment, TreeLimitKind},
};

impl Projector<'_, '_> {
    fn node_kind(&mut self, value: u64, kind: u32) -> Result<NodeKind, RuntimeError> {
        self.carrier(kind, Carrier::NodeKind)?;
        match self.runtime.variant(value, kind)?.case {
            0 => Ok(NodeKind::Null),
            1 => Ok(NodeKind::Boolean),
            2 => Ok(NodeKind::Number),
            3 => Ok(NodeKind::String),
            4 => Ok(NodeKind::List),
            5 => Ok(NodeKind::Object),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    pub(super) fn codec_issue(&mut self, value: u64, kind: u32) -> Result<(), RuntimeError> {
        if self.builder.stopped() {
            return Ok(());
        }
        let selected = self.runtime.variant(value, kind)?.case;
        let issue = match selected {
            0 => FieldIssue::Required,
            1 => FieldIssue::NullDisallowed,
            2 => FieldIssue::UnknownField,
            5 => FieldIssue::FractionalNumber,
            6 => FieldIssue::NegativeNumber,
            3 => {
                let (value, kind, _) = self
                    .payload(value, kind)?
                    .ok_or(RuntimeError::InvalidKind)?;
                self.carrier(kind, Carrier::NodeMismatch)?;
                let (expected, expected_kind) = self.field(value, kind, 0)?;
                let expected = self.node_kind(expected, expected_kind)?;
                let (actual, actual_kind) = self.field(value, kind, 1)?;
                let actual = self.node_kind(actual, actual_kind)?;
                FieldIssue::WrongKind { expected, actual }
            }
            4 => {
                // Dynamic keys remain protected; no key bytes are selected.
                self.omitted(rava_source::evidence::OmissionCause::Protected)?;
                return Ok(());
            }
            7 => {
                let (value, kind, _) = self
                    .payload(value, kind)?
                    .ok_or(RuntimeError::InvalidKind)?;
                self.carrier(kind, Carrier::TreeLimit)?;
                let (limit, limit_kind) = self.field(value, kind, 0)?;
                self.carrier(limit_kind, Carrier::TreeLimitKind)?;
                let limit = match self.runtime.variant(limit, limit_kind)?.case {
                    0 => TreeLimitKind::Nodes,
                    1 => TreeLimitKind::Depth,
                    2 => TreeLimitKind::StringBytes,
                    3 => TreeLimitKind::NumberBits,
                    _ => return Err(RuntimeError::InvalidKind),
                };
                let (maximum, maximum_kind) = self.field(value, kind, 1)?;
                let Some(maximum) = self.natural(
                    maximum,
                    maximum_kind,
                    self.builder.remaining_bytes().saturating_sub(32),
                )?
                else {
                    return Ok(());
                };
                let (observed, observed_kind) = self.field(value, kind, 2)?;
                let Some(observed) = self.natural(
                    observed,
                    observed_kind,
                    self.builder
                        .remaining_bytes()
                        .saturating_sub(32 + maximum.decimal_bytes()),
                )?
                else {
                    return Ok(());
                };
                codec_evidence::issue_details_into(
                    &mut self.builder,
                    FieldIssue::LimitExceeded {
                        kind: limit,
                        maximum: &maximum,
                        observed: &observed,
                    },
                    None,
                    None,
                )
                .map_err(evidence_error)?;
                return Ok(());
            }
            _ => return Err(RuntimeError::InvalidKind),
        };
        codec_evidence::issue_details_into(&mut self.builder, issue, None, None)
            .map_err(evidence_error)?;
        Ok(())
    }
    pub(super) fn codec_context(&mut self, value: u64, kind: u32) -> Result<(), RuntimeError> {
        self.carrier(kind, Carrier::CodecContext)?;
        let (mut cursor, list) = self.field(value, kind, 0)?;
        let (link, segment_kind) = self.runtime.list_shape(list)?;
        self.carrier(segment_kind, Carrier::CodecPathSegment)?;
        while !self.builder.stopped() {
            self.work(1)?;
            let node = self.runtime.variant(cursor, list)?;
            if node.case == 0 {
                break;
            }
            let pair = node.payload.ok_or(RuntimeError::InvalidKind)?;
            let segment = self.runtime.rf(pair, link, 0)?;
            let (value, kind, case) = self
                .payload(segment, segment_kind)?
                .ok_or(RuntimeError::InvalidKind)?;
            let retained = match case {
                0 => {
                    if kind != 4 {
                        return Err(RuntimeError::InvalidKind);
                    }
                    codec_evidence::path_segment_into(
                        &mut self.builder,
                        PathSegment::Field(self.runtime.get_string(value)?),
                        self.context.declaration,
                        None,
                    )
                    .map_err(evidence_error)?
                }
                1 => {
                    let Some(index) = self.natural(
                        value,
                        kind,
                        self.builder.remaining_bytes().saturating_sub(64),
                    )?
                    else {
                        break;
                    };
                    codec_evidence::path_segment_into(
                        &mut self.builder,
                        PathSegment::Element(&index),
                        self.context.declaration,
                        None,
                    )
                    .map_err(evidence_error)?
                }
                _ => return Err(RuntimeError::InvalidKind),
            };
            if !retained {
                break;
            }
            cursor = self.runtime.rf(pair, link, 1)?;
        }
        Ok(())
    }
}
