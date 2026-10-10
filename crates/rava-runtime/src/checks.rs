//! Registered runtime representation checks.
macro_rules! checks {
    ($($variant:ident => ($id:literal, $description:literal)),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Check { $($variant),* }
        impl Check {
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];
            pub fn id(self) -> &'static str { match self { $(Self::$variant => $id),* } }
            pub fn description(self) -> &'static str { match self { $(Self::$variant => $description),* } }
        }
    }
}
checks! {
    RawComparisonRequiresGeneratedSemantics => ("raw_comparison_requires_generated_semantics", "this comparison requires its generated semantic plan"),
    SemanticWorkRegionMissing => ("semantic_work_region_missing", "semantic comparison work requires an active owned region"),
    TaskReferenceExecutionFailed => ("task_reference_execution_failed", "task reference execution failed"),
    ARecordLayoutRequiresAtLeastOneField => ("a_record_layout_requires_at_least_one_field", "a record layout requires at least one field"),
    AVariantLayoutRequiresAtLeastOneCase => ("a_variant_layout_requires_at_least_one_case", "a variant layout requires at least one case"),
    AudioLimitsRequireAnIdleRuntime => ("audio_limits_require_an_idle_runtime", "audio limits require an idle runtime"),
    CollectAllStoppedOnAnImperfectOutcome => ("collect_all_stopped_on_an_imperfect_outcome", "collect-all stopped on an imperfect outcome"),
    CompletedBatchLacksSettledOutcome => ("completed_batch_lacks_settled_outcome", "completed batch lacks settled outcome"),
    CyclicImmutableValue => ("cyclic_immutable_value", "cyclic immutable value"),
    ExecutionHasUnsettledAllocationFrames => ("execution_has_unsettled_allocation_frames", "execution has unsettled allocation frames"),
    FunctionalTypeLayoutDoesNotMatchItsRole => ("functional_type_layout_does_not_match_its_role", "functional type layout does not match its role"),
    IntegerLiteralBuilderIsNotOwnedByThisFrame => ("integer_literal_builder_is_not_owned_by_this_frame", "integer literal builder is not owned by this frame"),
    IntegerLiteralIsStillUnderConstruction => ("integer_literal_is_still_under_construction", "integer literal is still under construction"),
    IntegerValueIsSealed => ("integer_value_is_sealed", "integer value is sealed"),
    InvalidOrDuplicateRecordFieldName => ("invalid_or_duplicate_record_field_name", "invalid or duplicate record field name"),
    InvalidOrDuplicateRecordName => ("invalid_or_duplicate_record_name", "invalid or duplicate record name"),
    InvalidOrDuplicateVariantCaseName => ("invalid_or_duplicate_variant_case_name", "invalid or duplicate variant case name"),
    InvalidOrDuplicateVariantTypeName => ("invalid_or_duplicate_variant_type_name", "invalid or duplicate variant type name"),
    JSONResourceFailureLacksBudgetEvidence => ("j_s_o_n_resource_failure_lacks_budget_evidence", "JSON resource failure lacks budget evidence"),
    LiteralBuilderBelongsToAnotherFrame => ("literal_builder_belongs_to_another_frame", "literal builder belongs to another frame"),
    ManagedValueIsStillUnderConstruction => ("managed_value_is_still_under_construction", "managed value is still under construction"),
    MarkupResourceFailureLacksBudgetEvidence => ("markup_resource_failure_lacks_budget_evidence", "markup resource failure lacks budget evidence"),
    NativeTaskPanicked => ("native_task_panicked", "native task panicked"),
    PendingTailRootsAlreadyExist => ("pending_tail_roots_already_exist", "pending tail roots already exist"),
    RecordBuilderBelongsToItsCreatingFrame => ("record_builder_belongs_to_its_creating_frame", "record builder belongs to its creating frame"),
    RecordFieldAlreadyDefined => ("record_field_already_defined", "record field already defined"),
    RecordFieldAlreadyInitialized => ("record_field_already_initialized", "record field already initialized"),
    RecordFieldIsMissing => ("record_field_is_missing", "record field is missing"),
    RecordIsStillUnderConstruction => ("record_is_still_under_construction", "record is still under construction"),
    RecordSchemasAreFrozen => ("record_schemas_are_frozen", "record schemas are frozen"),
    RecordSchemasAreUnfinished => ("record_schemas_are_unfinished", "record schemas are unfinished"),
    RuntimeAlreadyRunning => ("runtime_already_running", "runtime already running"),
    RuntimeOperationPanicked => ("runtime_operation_panicked", "runtime operation panicked"),
    SelectorDiagnosticFormatting => ("selector_diagnostic_formatting", "selector diagnostic formatting"),
    StringBuilderIsNotOwnedByThisFrame => ("string_builder_is_not_owned_by_this_frame", "String builder is not owned by this frame"),
    StringLiteralIsStillUnderConstruction => ("string_literal_is_still_under_construction", "String literal is still under construction"),
    TheTaskStackPointerIsOutsideItsRegisteredBounds => ("the_task_stack_pointer_is_outside_its_registered_bounds", "the task stack pointer is outside its registered bounds"),
    TypeLabelIsUnfinished => ("type_label_is_unfinished", "type label is unfinished"),
    UnfinishedRecordLayout => ("unfinished_record_layout", "unfinished record layout"),
    UnfinishedVariantSchema => ("unfinished_variant_schema", "unfinished variant schema"),
    UnrootedValuesRemainAfterExecution => ("unrooted_values_remain_after_execution", "unrooted values remain after execution"),
    VariantCaseAlreadyDefined => ("variant_case_already_defined", "variant case already defined"),
    VariantIsUnderConstruction => ("variant_is_under_construction", "variant is under construction"),
    VariantSchemasAreUnfinished => ("variant_schemas_are_unfinished", "variant schemas are unfinished"),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RuntimeError;
    use rava_source::diagnostic::FactValue;
    #[test]
    fn runtime_checks_keep_identity_through_the_shared_diagnostic() {
        let mut ids = std::collections::BTreeSet::new();
        for check in Check::ALL {
            assert!(ids.insert(check.id()));
            let e = RuntimeError::Internal(*check)
                .diagnostic("E_RUNTIME", "return")
                .explanation
                .unwrap();
            e.validate().unwrap();
            assert!(e.facts.iter().any(
                |f| matches!(&f.value, FactValue::Invariant { check: id, .. } if id == check.id())
            ));
        }
    }
    #[test]
    fn resource_dispatch_preserves_the_core_schema_failure() {
        let error = rava_core::resources::Pattern::try_parse(&"A".repeat(16385)).unwrap_err();
        let original = error.diagnostic().explanation.unwrap();
        let diagnostic =
            RuntimeError::Verification(Box::new(error)).diagnostic("E_RUNTIME", "read cell");
        assert_eq!(diagnostic.code, "E_RUNTIME");
        let e = diagnostic.explanation.unwrap();
        e.validate().unwrap();
        assert!(original.facts.iter().all(|f| e.facts.contains(f)));
    }
}
