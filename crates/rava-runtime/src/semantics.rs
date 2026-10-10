//! Shared generated-comparison work regions and checked native registration.
use super::*;

pub const MAX_SEMANTIC_WORK: usize = rava_core::concepts::registration::MAX_WORK;
#[derive(Debug, Default)]
pub(super) struct WorkRegion {
    pub depth: usize,
    consumed: usize,
}
impl Runtime {
    pub fn begin_semantic_work(&mut self) -> Result<(), RuntimeError> {
        if self.frames.is_empty() {
            return Err(RuntimeError::MissingFrame);
        }
        if self.semantic_work.depth == 0 {
            self.semantic_work.consumed = 0;
        }
        self.semantic_work.depth = self
            .semantic_work
            .depth
            .checked_add(1)
            .filter(|depth| *depth <= MAX_SEMANTIC_WORK)
            .ok_or_else(|| {
                RuntimeError::budget("semantic work membership", MAX_SEMANTIC_WORK as u64, None)
            })?;
        Ok(())
    }
    pub fn semantic_work_tick(&mut self) -> Result<(), RuntimeError> {
        if self.semantic_work.depth == 0 {
            return Err(RuntimeError::Internal(
                checks::Check::SemanticWorkRegionMissing,
            ));
        }
        self.semantic_work.consumed =
            self.semantic_work.consumed.checked_add(1).ok_or_else(|| {
                RuntimeError::budget("semantic comparison work", MAX_SEMANTIC_WORK as u64, None)
            })?;
        if self.semantic_work.consumed > MAX_SEMANTIC_WORK {
            return Err(RuntimeError::budget(
                "semantic comparison work",
                MAX_SEMANTIC_WORK as u64,
                Some(self.semantic_work.consumed as u64),
            ));
        }
        self.tick()?;
        self.task_checkpoint()
    }
    pub fn end_semantic_work(&mut self) -> Result<(), RuntimeError> {
        let floor = self
            .frames
            .last()
            .ok_or(RuntimeError::MissingFrame)?
            .semantic_depth;
        if self.semantic_work.depth <= floor {
            return Err(RuntimeError::Internal(
                checks::Check::SemanticWorkRegionMissing,
            ));
        }
        self.restore_semantic_work(self.semantic_work.depth - 1);
        Ok(())
    }
    pub(super) fn restore_semantic_work(&mut self, depth: usize) {
        self.semantic_work.depth = depth;
        if depth == 0 {
            self.semantic_work.consumed = 0;
        }
    }
    /// Settle a failed execution boundary. Inner successful returns use their
    /// frame's entry depth and retain the shared consumed counter.
    pub fn settle_semantic_work(&mut self) {
        self.restore_semantic_work(0);
        for frame in &mut self.frames {
            frame.semantic_depth = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_calls_share_work_and_return_restores_membership_only() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        r.begin_semantic_work().unwrap();
        for expected in 1..=5 {
            r.enter().unwrap();
            r.begin_semantic_work().unwrap();
            r.semantic_work_tick().unwrap();
            r.leave(0, 2).unwrap();
            assert_eq!(r.semantic_work.depth, 1);
            assert_eq!(r.semantic_work.consumed, expected);
        }
        r.end_semantic_work().unwrap();
        assert_eq!(r.semantic_work.consumed, 0);
        r.begin_semantic_work().unwrap();
        r.semantic_work_tick().unwrap();
        assert_eq!(r.semantic_work.consumed, 1);
        r.leave(0, 2).unwrap();
        assert_eq!(r.semantic_work.depth, 0);
    }
    #[test]
    fn exhausted_regions_do_not_refund_inner_work() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        r.begin_semantic_work().unwrap();
        r.semantic_work.consumed = MAX_SEMANTIC_WORK - 1;
        r.enter().unwrap();
        r.begin_semantic_work().unwrap();
        r.semantic_work_tick().unwrap();
        r.end_semantic_work().unwrap();
        r.leave(0, 2).unwrap();
        assert!(matches!(
            r.semantic_work_tick(),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "semantic comparison work",
                ..
            }))
        ));
        r.settle_semantic_work();
        r.begin_semantic_work().unwrap();
        r.semantic_work_tick().unwrap();
        assert_eq!(r.semantic_work.consumed, 1);
    }
    #[test]
    fn nested_end_cannot_close_callers_region_and_tail_exit_settles_membership() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        r.begin_semantic_work().unwrap();
        r.enter().unwrap();
        assert!(r.end_semantic_work().is_err());
        r.begin_semantic_work().unwrap();
        r.semantic_work_tick().unwrap();
        r.tail_begin().unwrap();
        r.tail_exit().unwrap();
        assert_eq!(r.semantic_work.depth, 1);
        assert_eq!(r.semantic_work.consumed, 1);
    }
    #[test]
    fn work_ticks_poll_existing_execution_limits_and_collection_transaction() {
        let mut r = Runtime::new(Limits {
            steps: Some(2),
            ..Limits::default()
        });
        r.enter().unwrap();
        r.begin_semantic_work().unwrap();
        r.collection_work = Some(0);
        r.semantic_work_tick().unwrap();
        assert_eq!(r.collection_work, Some(1));
        assert!(matches!(
            r.semantic_work_tick(),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "execution step",
                ..
            }))
        ));
        r.settle_semantic_work();
        assert_eq!(r.collection_work, Some(2));
    }
    #[test]
    fn semantic_work_polls_cancellation_and_can_be_settled() {
        let mut r = Runtime::default().with_task_limits(TaskLimits {
            cleanup_steps: 0,
            ..TaskLimits::default()
        });
        let token = rava_host::transport::Cancellation::default();
        r.set_execution_cancellation(token.clone()).unwrap();
        r.enter().unwrap();
        r.begin_semantic_work().unwrap();
        token.cancel();
        assert_eq!(r.semantic_work_tick(), Err(RuntimeError::TaskCancelled));
        r.settle_semantic_work();
        assert_eq!(r.semantic_work.depth, 0);
    }
}

impl Runtime {
    pub fn require_semantics(&mut self) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        if self.semantics_required {
            return Err(RuntimeError::InvalidKind);
        }
        self.semantics_required = true;
        Ok(())
    }
    pub fn register_semantics(
        &mut self,
        registration: rava_core::concepts::registration::Registration,
    ) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        if self.semantic_registration.is_some() {
            return Err(RuntimeError::InvalidKind);
        }
        registration
            .encode()
            .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        if registration.schema != rava_core::concepts::registration::SCHEMA_VERSION {
            return Err(RuntimeError::InvalidKind);
        }
        self.semantics_required = true;
        self.semantic_registration = Some(registration);
        Ok(())
    }
    pub fn register_semantics_json(&mut self, bytes: &[u8]) -> Result<(), RuntimeError> {
        if bytes.len() > rava_core::concepts::registration::MAX_REGISTRATION_BYTES {
            return Err(RuntimeError::InvalidKind);
        }
        let registration = serde_json::from_slice(bytes).map_err(|_| RuntimeError::InvalidKind)?;
        self.register_semantics(registration)
    }
    pub(super) fn seal_semantics(&mut self) -> Result<(), RuntimeError> {
        if self.semantics_required && self.semantic_registration.is_none() {
            return Err(RuntimeError::InvalidKind);
        }
        if let Some(registration) = &self.semantic_registration {
            let kinds: Vec<_> = (0..self.schemas.len())
                .map(|i| RECORD_KIND_BASE + i as u32)
                .chain((0..self.variant_schemas.len()).map(|i| VARIANT_KIND_BASE + i as u32))
                .collect();
            self.checked_semantics = Some(
                rava_core::concepts::registration::validate(self, &kinds, registration)
                    .map_err(|e| RuntimeError::Verification(Box::new(e)))?,
            );
        }
        Ok(())
    }
    pub(super) fn check_raw_comparison(&self, kind: u32, order: bool) -> Result<(), RuntimeError> {
        use rava_core::concepts::ComparisonCapability as Capability;
        if self.checked_semantics.as_ref().is_some_and(|s| {
            !s.permits_raw(
                kind,
                if order {
                    Capability::Order
                } else {
                    Capability::Equality
                },
            )
        }) {
            Err(RuntimeError::Internal(
                checks::Check::RawComparisonRequiresGeneratedSemantics,
            ))
        } else {
            Ok(())
        }
    }
    pub(super) fn semantic_transfer_allowed(&self, kind: u32) -> Option<bool> {
        self.checked_semantics.as_ref().map(|s| {
            kind <= 4
                || s.row(kind).is_some_and(|r| {
                    r.safety.transferable != rava_core::concepts::TransferSafety::Forbidden
                })
        })
    }
    pub(super) fn check_semantic_copy(
        &self,
        operation: u32,
        args: &[(u64, u32)],
    ) -> Result<(), RuntimeError> {
        if rava_core::resources::discards_affine(operation)
            && let Some(semantics) = &self.checked_semantics
            && args.iter().any(|(_, kind)| {
                *kind > 4 && semantics.row(*kind).is_none_or(|r| !r.safety.copyable)
            })
        {
            return Err(RuntimeError::InvalidKind);
        }
        Ok(())
    }
    pub(super) fn check_raw_collection(
        &self,
        operation: u32,
        args: &[(u64, u32)],
    ) -> Result<(), RuntimeError> {
        if self.checked_semantics.is_none() {
            return Ok(());
        }
        let first = || {
            args.first()
                .map(|(_, k)| *k)
                .ok_or(RuntimeError::InvalidKind)
        };
        let compared = match operation {
            1 => Some((self.list_shape(first()?)?.1, false)),
            2 | 3 | 13..=16 => Some((
                self.field_kind(self.list_shape(first()?)?.1, 0)?,
                matches!(operation, 13 | 14),
            )),
            4..=6 => Some((self.list_shape(self.field_kind(first()?, 0)?)?.1, false)),
            7 | 12 => Some((first()?, false)),
            10 => Some((self.list_shape(self.field_kind(first()?, 0)?)?.1, true)),
            11 => Some((
                self.field_kind(self.list_shape(self.field_kind(first()?, 0)?)?.1, 0)?,
                true,
            )),
            _ => None,
        };
        if let Some((kind, order)) = compared {
            self.check_raw_comparison(kind, order)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod registration_tests {
    use super::*;
    use rava_core::concepts::registration::{ComparisonMode, Registration, Rule, SemanticRow};
    use rava_core::concepts::{ConcreteSafety, TransferSafety};
    fn registration() -> Registration {
        Registration {
            schema: 1,
            rows: vec![],
        }
    }
    #[test]
    fn pure_profile_requires_one_registration_and_freezes_it() {
        let mut r = Runtime::default();
        r.require_semantics().unwrap();
        assert!(r.seal_schemas().is_err());
        r.register_semantics(registration()).unwrap();
        assert!(r.register_semantics(registration()).is_err());
        r.seal_schemas().unwrap();
        assert!(r.register_semantics(registration()).is_err());
        assert!(r.require_semantics().is_err());
    }
    #[test]
    fn registration_rejects_unknown_version_extra_rows_and_wire_fields() {
        let mut r = Runtime::default();
        let mut table = registration();
        table.schema = 2;
        assert!(r.register_semantics(table).is_err());
        assert!(
            r.register_semantics_json(br#"{"schema":1,"rows":[],"extra":true}"#)
                .is_err()
        );
        let mut table = registration();
        table.rows.push(SemanticRow {
            kind: 256,
            comparison: ComparisonMode::None,
            equality: Rule::None,
            order: Rule::None,
            needs_source_comparison: false,
            safety: ConcreteSafety {
                copyable: true,
                comparison_safe: true,
                transferable: TransferSafety::Guaranteed,
            },
        });
        r.register_semantics(table).unwrap();
        assert!(r.seal_schemas().is_err());
    }
}

#[cfg(test)]
mod raw_tests {
    use super::*;
    use rava_core::concepts::registration::{ComparisonMode, Registration, Rule, SemanticRow};
    use rava_core::concepts::{ConcreteSafety, ContainerRule, TransferSafety};
    use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind};
    fn runtime() -> Runtime {
        let mut r = Runtime::default();
        for (kind, name, field) in [
            (RECORD_KIND_BASE, "Token", 0),
            (RECORD_KIND_BASE + 1, "Holder", RECORD_KIND_BASE),
        ] {
            r.schema_begin(kind, 1).unwrap();
            for ch in name.chars() {
                r.schema_name(kind, None, ch as u32).unwrap();
            }
            for ch in "value".chars() {
                r.schema_name(kind, Some(0), ch as u32).unwrap();
            }
            r.schema_field(kind, 0, field).unwrap();
            r.type_role(kind, 0).unwrap();
            for ch in name.chars() {
                r.type_label(kind, ch as u32).unwrap();
            }
            let key = SymbolKey {
                module: ModuleIdentity::Project {
                    domain: "Example".into(),
                },
                kind: SymbolKind::Record,
                name: vec![name.into()],
            };
            r.type_nominal(
                kind,
                rava_core::NominalIdentity {
                    declaration: key.clone(),
                    arguments: vec![],
                    public: true,
                },
            )
            .unwrap();
            r.type_form(
                kind,
                InlineType::Named {
                    declaration: key,
                    arguments: vec![],
                    opaque: false,
                },
                None,
            )
            .unwrap();
        }
        let safety = ConcreteSafety {
            copyable: true,
            comparison_safe: true,
            transferable: TransferSafety::Guaranteed,
        };
        r.register_semantics(Registration {
            schema: 1,
            rows: vec![
                SemanticRow {
                    kind: RECORD_KIND_BASE,
                    comparison: ComparisonMode::Generated,
                    equality: Rule::Selected { result: 0 },
                    order: Rule::Selected { result: 0 },
                    needs_source_comparison: true,
                    safety,
                },
                SemanticRow {
                    kind: RECORD_KIND_BASE + 1,
                    comparison: ComparisonMode::Generated,
                    equality: Rule::Structural {
                        container: ContainerRule::Record,
                        children: vec![RECORD_KIND_BASE],
                    },
                    order: Rule::None,
                    needs_source_comparison: true,
                    safety,
                },
            ],
        })
        .unwrap();
        r.enter().unwrap();
        r
    }
    #[test]
    fn raw_same_handle_and_enclosing_record_cannot_bypass_selected_comparison() {
        let mut r = runtime();
        let int = r.allocate(BigInt::from(42)).unwrap();
        let token = r.start_record(RECORD_KIND_BASE).unwrap();
        r.record_set(token, 0, int, 0).unwrap();
        r.seal_record(token).unwrap();
        let holder = r.start_record(RECORD_KIND_BASE + 1).unwrap();
        r.record_set(holder, 0, token, RECORD_KIND_BASE).unwrap();
        r.seal_record(holder).unwrap();
        assert!(r.record_equal(token, token).is_err());
        assert!(r.record_equal(holder, holder).is_err());
        assert!(
            r.check_raw_collection(7, &[(token, RECORD_KIND_BASE)])
                .is_err()
        );
        assert!(r.check_raw_comparison(RECORD_KIND_BASE, true).is_err());
        let mut child = Runtime::default();
        child.install_task_schemas(&r.task_schemas());
        assert!(child.check_raw_comparison(RECORD_KIND_BASE, false).is_err());
    }
}
