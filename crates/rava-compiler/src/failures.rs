//! Failures of compiler decisions already established by source checking.
use rava_source::{
    Diagnostic, Span,
    diagnostic::{Explanation, FactValue, Reason},
};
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
    DurationUnit => ("duration_unit", "The lexer must identify a supported duration unit before checking its scale."),
    NestedPatternRequiresNormalization => ("nested_pattern_requires_normalization", "Normalization lowers nested patterns to payload bindings."),
    ReservedRecordName => ("reserved_record_name", "Source checking and normalization must preserve reserved record name."),
    DuplicateRecordName => ("duplicate_record_name", "Source checking and normalization must preserve duplicate record name."),
    ReservedVariantName => ("reserved_variant_name", "Source checking and normalization must preserve reserved variant name."),
    DuplicateVariantName => ("duplicate_variant_name", "Source checking and normalization must preserve duplicate variant name."),
    DuplicateRecordField => ("duplicate_record_field", "Source checking and normalization must preserve duplicate record field."),
    ResolvedType => ("resolved_type", "Source checking and normalization must preserve resolved type."),
    RequiredType => ("required_type", "Source checking and normalization must preserve required type."),
    RecordPatternOwner => ("record_pattern_owner", "Source checking and normalization must preserve record pattern owner."),
    UniquePatternField => ("unique_pattern_field", "Source checking and normalization must preserve unique pattern field."),
    UniquePatternBinding => ("unique_pattern_binding", "Source checking and normalization must preserve unique pattern binding."),
    PatternFieldExists => ("pattern_field_exists", "Source checking and normalization must preserve pattern field exists."),
    RecordTypeExists => ("record_type_exists", "Source checking and normalization must preserve record type exists."),
    RecordConstructorOwner => ("record_constructor_owner", "Source checking and normalization must preserve record constructor owner."),
    RecordFieldExists => ("record_field_exists", "Source checking and normalization must preserve record field exists."),
    UniqueRecordValueField => ("unique_record_value_field", "Source checking and normalization must preserve unique record value field."),
    CompleteRecordValue => ("complete_record_value", "Source checking and normalization must preserve complete record value."),
    ProjectionOwner => ("projection_owner", "Source checking and normalization must preserve projection owner."),
    ProjectionFieldExists => ("projection_field_exists", "Source checking and normalization must preserve projection field exists."),
    ReachableMatchArm => ("reachable_match_arm", "Source checking and normalization must preserve reachable match arm."),
    ExhaustiveMatch => ("exhaustive_match", "Source checking and normalization must preserve exhaustive match."),
    ReachableStatement => ("reachable_statement", "Source checking and normalization must preserve reachable statement."),
    UniqueLocalBinding => ("unique_local_binding", "Source checking and normalization must preserve unique local binding."),
    RepeatCompletes => ("repeat_completes", "Source checking and normalization must preserve repeat completes."),
    LoopDestination => ("loop_destination", "Source checking and normalization must preserve loop destination."),
    YieldDestination => ("yield_destination", "Source checking and normalization must preserve yield destination."),
    MatchArmCompletes => ("match_arm_completes", "Source checking and normalization must preserve match arm completes."),
    UnambiguousConstructor => ("unambiguous_constructor", "Source checking and normalization must preserve unambiguous constructor."),
    ConstructorExists => ("constructor_exists", "Source checking and normalization must preserve constructor exists."),
    PatternPayloadArity => ("pattern_payload_arity", "Source checking and normalization must preserve pattern payload arity."),
    ConstructorPayloadArity => ("constructor_payload_arity", "Source checking and normalization must preserve constructor payload arity."),
    UniqueVariantCase => ("unique_variant_case", "Source checking and normalization must preserve unique variant case."),
    CallableBinding => ("callable_binding", "Source checking and normalization must preserve callable binding."),
    FunctionExists => ("function_exists", "Source checking and normalization must preserve function exists."),
    CallEffects => ("call_effects", "Source checking and normalization must preserve call effects."),
    CallLabelExists => ("call_label_exists", "Source checking and normalization must preserve call label exists."),
    UniqueCallLabel => ("unique_call_label", "Source checking and normalization must preserve unique call label."),
    CompleteCallLabels => ("complete_call_labels", "Source checking and normalization must preserve complete call labels."),
    CallablePrimitiveBinding => ("callable_primitive_binding", "Source checking and normalization must preserve callable primitive binding."),
    PrimitiveLabelExists => ("primitive_label_exists", "Source checking and normalization must preserve primitive label exists."),
    UniquePrimitiveLabel => ("unique_primitive_label", "Source checking and normalization must preserve unique primitive label."),
    CompletePrimitiveLabels => ("complete_primitive_labels", "Source checking and normalization must preserve complete primitive labels."),
    CompleteExpression => ("complete_expression", "Source checking and normalization must preserve complete expression."),
    NormalizedLiteral => ("normalized_literal", "Source checking and normalization must preserve normalized literal."),
    BoundName => ("bound_name", "Source checking and normalization must preserve bound name."),
    OrderedOperands => ("ordered_operands", "Source checking and normalization must preserve ordered operands."),
    ReservedFunctionName => ("reserved_function_name", "Source checking and normalization must preserve reserved function name."),
    UniqueFunctionName => ("unique_function_name", "Source checking and normalization must preserve unique function name."),
    UniqueParameterLabel => ("unique_parameter_label", "Source checking and normalization must preserve unique parameter label."),
    UniqueParameterBinding => ("unique_parameter_binding", "Source checking and normalization must preserve unique parameter binding."),
    UniqueEffect => ("unique_effect", "Source checking and normalization must preserve unique effect."),
    KnownEffect => ("known_effect", "Source checking and normalization must preserve known effect."),
    ReservedNativeFunctionName => ("reserved_native_function_name", "Source checking and normalization must preserve reserved native function name."),
    FunctionCompletes => ("function_completes", "Source checking and normalization must preserve function completes."),
    NumericOperands => ("numeric_operands", "Source checking and normalization must preserve numeric operands."),
    CompleteNormalizedExpression => ("complete_normalized_expression", "Source checking and normalization must preserve complete normalized expression."),
    NativePreludeOperation => ("native_prelude_operation", "Source checking and normalization must preserve native prelude operation."),
    PrimitiveSignature => ("primitive_signature", "Source checking and normalization must preserve primitive signature."),
    ATerminatingBlockWasUsedAsAnOperand => ("a_terminating_block_was_used_as_an_operand", "a terminating block was used as an operand"),
    AssessmentResultType => ("assessment_result_type", "assessment result type"),
    CallArgumentSpansReferToDifferentSourceRevisions => ("call_argument_spans_refer_to_different_source_revisions", "call argument spans refer to different source revisions"),
    CallableListExpected => ("callable_list_expected", "callable list expected"),
    CollectionPatternRequiresNormalization => ("collection_pattern_requires_normalization", "collection pattern requires normalization"),
    DivisionRequiresOutcomeElaboration => ("division_requires_outcome_elaboration", "division requires outcome elaboration"),
    DivisionRequiresTwoOperands => ("division_requires_two_operands", "division requires two operands"),
    ExhaustiveDispatchRequiresAnUnguardedFinalArm => ("exhaustive_dispatch_requires_an_unguarded_final_arm", "exhaustive dispatch requires an unguarded final arm"),
    ExpectedAFunctionSignature => ("expected_a_function_signature", "expected a function signature"),
    ExpectedANormalizedNominalType => ("expected_a_normalized_nominal_type", "expected a normalized nominal type"),
    ExpectedANormalizedVariant => ("expected_a_normalized_variant", "expected a normalized variant"),
    ExtremumListTypeExpected => ("extremum_list_type_expected", "extremum list type expected"),
    ExtremumSignatureExpected => ("extremum_signature_expected", "extremum signature expected"),
    FoldListTypeExpected => ("fold_list_type_expected", "fold list type expected"),
    FoldSignatureExpected => ("fold_signature_expected", "fold signature expected"),
    ForEachExitRequiresNormalization => ("for_each_exit_requires_normalization", "for-each exit requires normalization"),
    ForEachRequiresNormalization => ("for_each_requires_normalization", "for each requires normalization"),
    FunctionBodyWasNotChecked => ("function_body_was_not_checked", "function body was not checked"),
    FunctionTypeRequiresNormalization => ("function_type_requires_normalization", "function type requires normalization"),
    FunctionalSyntaxRequiresElaboration => ("functional_syntax_requires_elaboration", "functional syntax requires elaboration"),
    GenericTypeRequiresNormalization => ("generic_type_requires_normalization", "generic type requires normalization"),
    HelperRequiresFunctionType => ("helper_requires_function_type", "helper requires function type"),
    InternalControlFormReachedSourceChecking => ("internal_control_form_reached_source_checking", "internal control form reached source checking"),
    InternalSyntaxReachedSourceChecking => ("internal_syntax_reached_source_checking", "internal syntax reached source checking"),
    InvalidCollectionOperation => ("invalid_collection_operation", "invalid collection operation"),
    InvalidConcreteNominalType => ("invalid_concrete_nominal_type", "invalid concrete nominal type"),
    ListTypeExpected => ("list_type_expected", "list type expected"),
    LiteralPatternExpected => ("literal_pattern_expected", "literal pattern expected"),
    LoopTransferRequiresItsValue => ("loop_transfer_requires_its_value", "loop transfer requires its value"),
    MapSignatureExpected => ("map_signature_expected", "map signature expected"),
    MappedListExpected => ("mapped_list_expected", "mapped list expected"),
    MatchStatementExpected => ("match_statement_expected", "match statement expected"),
    MissingConstantType => ("missing_constant_type", "missing constant type"),
    MissingForEachContinuation => ("missing_for_each_continuation", "missing for-each continuation"),
    MissingNormalizedLoopDestination => ("missing_normalized_loop_destination", "missing normalized loop destination"),
    MissingNormalizedTypeMetadata => ("missing_normalized_type_metadata", "missing normalized type metadata"),
    MissingRuleIdentity => ("missing_rule_identity", "missing rule identity"),
    MissingSourceTypeDeclaration => ("missing_source_type_declaration", "missing source type declaration"),
    MissingTaskDispatcher => ("missing_task_dispatcher", "missing task dispatcher"),
    NarrativeExpressionRequiresElaboration => ("narrative_expression_requires_elaboration", "narrative expression requires elaboration"),
    NegativeIntegerPatternExpected => ("negative_integer_pattern_expected", "negative integer pattern expected"),
    NormalizedCaseIndexIsUnavailable => ("normalized_case_index_is_unavailable", "normalized case index is unavailable"),
    NormalizedListLinkIsMissing => ("normalized_list_link_is_missing", "normalized list link is missing"),
    NormalizedListTypeIsMissing => ("normalized_list_type_is_missing", "normalized list type is missing"),
    NormalizedLoopTargetIsUnavailable => ("normalized_loop_target_is_unavailable", "normalized loop target is unavailable"),
    PreludeFunctionSignatureExpected => ("prelude_function_signature_expected", "prelude function signature expected"),
    QueryCallbackTypeExpected => ("query_callback_type_expected", "query callback type expected"),
    ConstantRepresentation => ("constant_representation", "Rava could not preserve this constant's source representation."),
    RuleDependencyIsMissingACheckedBody => ("rule_dependency_is_missing_a_checked_body", "rule dependency is missing a checked body"),
    RuleHelperIdentity => ("rule_helper_identity", "rule helper identity"),
    SemanticCallSignatureIsAbsent => ("semantic_call_signature_is_absent", "semantic call signature is absent"),
    SemanticCallTargetIsAbsent => ("semantic_call_target_is_absent", "semantic call target is absent"),
    SpecializationTypeArgumentCountDiffers => ("specialization_type_argument_count_differs", "specialization type argument count differs"),
    StateResultExpressionRequired => ("state_result_expression_required", "state/result expression required"),
    TaskJobsArgumentMissing => ("task_jobs_argument_missing", "task jobs argument missing"),
    TaskListExpected => ("task_list_expected", "task list expected"),
    UnexpectedLiteralPattern => ("unexpected_literal_pattern", "unexpected literal pattern"),
    UnexpectedNegativePattern => ("unexpected_negative_pattern", "unexpected negative pattern"),
    ParsedSnapshot => ("parsed_snapshot", "The parsed module must belong to the current source revision."),
    DocumentRepresentation => ("document_representation", "A checked document must retain its valid source representation."),
    PackageRepresentation => ("package_representation", "Package linking must preserve complete syntax and original source identities."),
}
pub fn internal(check: Check, rule: &'static str, span: Span) -> Diagnostic {
    diagnostic(check, rule, Some(span))
}
pub fn diagnostic(check: Check, rule: &'static str, span: Option<Span>) -> Diagnostic {
    let mut e = Explanation::new(Reason::CoreVerification);
    e.fact(
        FactValue::Operation("compile the checked program".into()),
        span,
    );
    e.fact(
        FactValue::Invariant {
            phase: "lowering".into(),
            check: check.id().into(),
            subject: None,
            expected: None,
            observed: None,
        },
        span,
    );
    e.fact(
        FactValue::Requirement {
            rule: rule.into(),
            detail: check.description().into(),
        },
        span,
    );
    let mut d = Diagnostic::error(
        "E_CORE",
        "Rava could not finish compiling this part of the program.",
    )
    .explained(e);
    d.rule = Some(rule);
    if let Some(span) = span {
        d.labels.push(rava_source::Label {
            span,
            primary: true,
            message: "The affected source is here.".into(),
        });
    }
    d.notes
        .push(format!("Compiler check: {}", check.description()));
    d.notes
        .push("Keep this program and report the failure to the Rava compiler project.".into());
    d
}

/// An ordinary source check has succeeded before these lowering assertions run.
/// Retain its historical code while identifying the broken compiler invariant.
pub fn lowered(
    check: Check,
    code: &'static str,
    rule: &'static str,
    detail: impl Into<String>,
    span: Span,
) -> Diagnostic {
    let mut d = diagnostic(check, rule, Some(span));
    d.code = code;
    let detail = detail.into();
    if let Some(e) = &mut d.explanation {
        for fact in &mut e.facts {
            if let FactValue::Invariant { observed, .. } = &mut fact.value {
                *observed = Some(detail.clone());
            }
        }
    }
    d.notes.insert(0, detail);
    d
}

pub fn unavailable(
    name: &str,
    role: &str,
    milestone: u8,
    code: &'static str,
    span: Span,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::BackendAvailability);
    e.fact(
        FactValue::Name {
            spelling: name.into(),
            namespace: role.into(),
        },
        Some(span),
    );
    e.fact(
        FactValue::Requirement {
            rule: "R003".into(),
            detail: format!("The `{name}` {role} requires implementation profile M{milestone:02}."),
        },
        Some(span),
    );
    let mut d = Diagnostic::at(
        code,
        "R003",
        format!("The `{name}` {role} is unavailable in this compiler profile."),
        span,
    )
    .explained(e);
    d.notes.push(format!("Use `rava --help` for the supported profile and `rava primitives` for available operations. `{name}` requires profile M{milestone:02}."));
    d
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registered_checks_have_distinct_identities_and_complete_evidence() {
        let mut ids = std::collections::BTreeSet::new();
        for check in Check::ALL {
            assert!(ids.insert(check.id()));
            diagnostic(*check, "R068", None)
                .explanation
                .unwrap()
                .validate()
                .unwrap();
        }
    }
    #[test]
    fn unavailable_profile_records_the_named_feature_and_required_profile() {
        let source = rava_source::SourceStore::default()
            .add(
                "future.rava",
                b"Future",
                rava_source::SourceLimit::default(),
            )
            .unwrap();
        let d = unavailable(
            "Future",
            "type",
            9,
            "E_UNAVAILABLE",
            source.span(0..6).unwrap(),
        );
        let e = d.explanation.unwrap();
        assert_eq!(e.reason, Reason::BackendAvailability);
        e.validate().unwrap();
        assert!(d.notes[0].contains("M09"));
    }
}
