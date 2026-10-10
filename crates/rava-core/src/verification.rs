//! Registered checks at the native core boundary. Producers select identities;
//! adapters never infer a failed invariant from its English description.
use rava_source::{
    Diagnostic, Label, Span,
    diagnostic::{Explanation, FactValue, Reason},
};
macro_rules! checks {
    ($($variant:ident => ($id:literal, $phase:literal, $description:literal)),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Check { $($variant),* }
        impl Check {
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];
            pub fn id(self) -> &'static str { match self { $(Self::$variant => $id),* } }
            pub fn phase(self) -> &'static str { match self { $(Self::$variant => $phase),* } }
            pub fn description(self) -> &'static str { match self { $(Self::$variant => $description),* } }
        }
    }
}
checks! {
    AdapterArgumentMismatch => ("adapters.adapter_argument_mismatch", "adapters", "adapter call arguments differ from the admitted operation signature"),
    AdapterCallWithoutTable => ("adapters.adapter_call_without_table", "adapters", "adapter call needs a verified adapter table"),
    AdapterIndexOutOfRange => ("adapters.adapter_index_out_of_range", "adapters", "adapter call names no admitted adapter operation"),
    AdapterResultMismatch => ("adapters.adapter_result_mismatch", "adapters", "adapter call result differs from the admitted operation signature"),
    AdapterTableInvalid => ("adapters.adapter_table_invalid", "adapters", "adapter table is malformed or exceeds its bounds"),
    AffineScalarLayout => ("resource_flow.affine_scalar_layout", "resource_flow", "affine scalar layout"),
    AllocationEndRequiresAScope => ("allocation.allocation_end_requires_a_scope", "allocation", "allocation end requires a scope"),
    AllocationRenewalRequiresAScope => ("allocation.allocation_renewal_requires_a_scope", "allocation", "allocation renewal requires a scope"),
    AllocationScopeDepthExceeded => ("allocation.allocation_scope_depth_exceeded", "allocation", "allocation scope depth exceeded"),
    AllocationScopeStacksDifferAcrossControlFlowEdges => ("allocation.allocation_scope_stacks_differ_across_control_flow_edges", "allocation", "allocation scope stacks differ across control-flow edges"),
    ArithmeticNeedsMatchingNumericOperands => ("lib.arithmetic_needs_matching_numeric_operands", "lib", "arithmetic needs matching numeric operands"),
    AsNumberRequiresInt => ("lib.as_number_requires_int", "lib", "as number requires Int"),
    AssessmentConcernsRequireConcernElements => ("metadata.assessment_concerns_require_concern_elements", "metadata", "Assessment concerns require Concern elements"),
    AssessmentConcernsRequireList => ("metadata.assessment_concerns_require_list", "metadata", "assessment concerns require List"),
    BlockArgumentArityMismatch => ("lib.block_argument_arity_mismatch", "lib", "block argument arity mismatch"),
    BlockArgumentTypeMismatch => ("lib.block_argument_type_mismatch", "lib", "block argument type mismatch"),
    BranchConditionNeedsBool => ("lib.branch_condition_needs_bool", "lib", "branch condition needs Bool"),
    CallArgumentTypeMismatch => ("lib.call_argument_type_mismatch", "lib", "call argument type mismatch"),
    CallArityMismatch => ("lib.call_arity_mismatch", "lib", "call arity mismatch"),
    CalleeEffectsExceedCallerDeclaration => ("lib.callee_effects_exceed_caller_declaration", "lib", "callee effects exceed caller declaration"),
    CarrierFieldRequiresAList => ("metadata.carrier_field_requires_a_list", "metadata", "carrier field requires a List"),
    CarrierRequiresListStorage => ("metadata.carrier_requires_list_storage", "metadata", "carrier requires List storage"),
    CollectionArgumentCountMismatch => ("lib.collection_argument_count_mismatch", "lib", "collection argument count mismatch"),
    CollectionElementOrResultTypeMismatch => ("collections.collection_element_or_result_type_mismatch", "collections", "collection element or result type mismatch"),
    CollectionKeysMustSupportEquality => ("collections.collection_keys_must_support_equality", "collections", "collection keys must support equality"),
    CollectionOperationExpectedARecordCarrier => ("collections.collection_operation_expected_a_record_carrier", "collections", "collection operation expected a record carrier"),
    CollectionOperationExpectedATaggedResult => ("collections.collection_operation_expected_a_tagged_result", "collections", "collection operation expected a tagged result"),
    CollectionResultPayloadIsMissing => ("collections.collection_result_payload_is_missing", "collections", "collection result payload is missing"),
    CollectionRole => ("collections.collection_role", "collections", "collection operation requires a different role"),
    ComparisonOperandMismatch => ("lib.comparison_operand_mismatch", "lib", "comparison operand mismatch"),
    ConcatenateRequiresStringOperands => ("lib.concatenate_requires_string_operands", "lib", "concatenate requires String operands"),
    ConditionalBranchTargetsReceiveNoParameters => ("lib.conditional_branch_targets_receive_no_parameters", "lib", "conditional branch targets receive no parameters"),
    DataNodeRequiresItsNominalRole => ("resources.data_node_requires_its_nominal_role", "resources", "DataNode requires its nominal role"),
    DataOriginIsAbsentFromSourceMap => ("lib.data_origin_is_absent_from_source_map", "lib", "data origin is absent from source map"),
    DefinitionHasInvalidRegisterIdentity => ("lib.definition_has_invalid_register_identity", "lib", "definition has invalid register identity"),
    DictionaryKeysMustSupportStructuralEquality => ("metadata.dictionary_keys_must_support_structural_equality", "metadata", "Dictionary keys must support structural equality"),
    DictionaryStorageRequiresPairs => ("metadata.dictionary_storage_requires_pairs", "metadata", "Dictionary storage requires pairs"),
    DivisionNeedsMatchingExactNumericOperands => ("lib.division_needs_matching_exact_numeric_operands", "lib", "division needs matching exact numeric operands"),
    DuplicateBuiltinNominalIdentity => ("metadata.duplicate_builtin_nominal_identity", "metadata", "duplicate builtin nominal identity"),
    DuplicateFunctionName => ("lib.duplicate_function_name", "lib", "duplicate function name"),
    DuplicateParameterLabel => ("lib.duplicate_parameter_label", "lib", "duplicate parameter label"),
    DuplicateTypeMetadata => ("metadata.duplicate_type_metadata", "metadata", "duplicate type metadata"),
    DuplicateRuleMetadata => ("metadata.duplicate_rule_metadata", "metadata", "duplicate rule and subject metadata"),
    DynamicNodeRequiresTaggedLayout => ("data.dynamic_node_requires_tagged_layout", "data", "dynamic node requires tagged layout"),
    DynamicTreeCaseNamesMismatch => ("data.dynamic_tree_case_names_mismatch", "data", "dynamic tree case names mismatch"),
    DynamicTreeComponentTypeMismatch => ("data.dynamic_tree_component_type_mismatch", "data", "dynamic tree component type mismatch"),
    DynamicTreeFieldNamesMismatch => ("data.dynamic_tree_field_names_mismatch", "data", "dynamic tree field names mismatch"),
    DynamicTreePrimitiveArityMismatch => ("data.dynamic_tree_primitive_arity_mismatch", "data", "dynamic tree primitive arity mismatch"),
    DynamicTreeRoleMismatch => ("data.dynamic_tree_role_mismatch", "data", "dynamic tree role mismatch"),
    EntryBlockCannotBeABranchTarget => ("lib.entry_block_cannot_be_a_branch_target", "lib", "entry block cannot be a branch target"),
    EntryBlockReceivesFunctionParametersDirectly => ("lib.entry_block_receives_function_parameters_directly", "lib", "entry block receives function parameters directly"),
    ExpectedList => ("resources.expected_list", "resources", "expected List"),
    ExpectedListLink => ("resources.expected_list_link", "resources", "expected List link"),
    ExpectedListLinkFields => ("resources.expected_list_link_fields", "resources", "expected List link fields"),
    ExpectedPair => ("resources.expected_pair", "resources", "expected Pair"),
    ExpectedPayload => ("resources.expected_payload", "resources", "expected payload"),
    ExpectedResourceRecord => ("resources.expected_resource_record", "resources", "expected resource record"),
    ExpectedResourceVariant => ("resources.expected_resource_variant", "resources", "expected resource variant"),
    ExpectedTaggedType => ("resources.expected_tagged_type", "resources", "expected tagged type"),
    ExplanationOriginAbsentFromSourceMap => ("lib.explanation_origin_absent_from_source_map", "lib", "explanation origin absent from source map"),
    FunctionBudgetExceeded => ("lib.function_budget_exceeded", "lib", "function budget exceeded"),
    FunctionContainingDataHasNoStructuralComparison => ("metadata.function_containing_data_has_no_structural_comparison", "metadata", "function-containing data has no structural comparison"),
    GroupItemsRequireList => ("metadata.group_items_require_list", "metadata", "group items require List"),
    GroupKeysMustSupportStructuralEquality => ("metadata.group_keys_must_support_structural_equality", "metadata", "Group keys must support structural equality"),
    InstructionResultTypeMismatch => ("lib.instruction_result_type_mismatch", "lib", "instruction result type mismatch"),
    InvalidAllocationScopeEdge => ("allocation.invalid_allocation_scope_edge", "allocation", "invalid allocation scope edge"),
    InvalidAllocationScopeGraphDimensions => ("allocation.invalid_allocation_scope_graph_dimensions", "allocation", "invalid allocation-scope graph dimensions"),
    InvalidBlockDestination => ("lib.invalid_block_destination", "lib", "invalid block destination"),
    InvalidCoreDimensions => ("lib.invalid_core_dimensions", "lib", "invalid core dimensions"),
    InvalidExactNumberConstant => ("lib.invalid_exact_number_constant", "lib", "invalid exact Number constant"),
    InvalidFunctionIdentity => ("lib.invalid_function_identity", "lib", "invalid function identity"),
    InvalidIntegerConstant => ("lib.invalid_integer_constant", "lib", "invalid integer constant"),
    InvalidListLayout => ("resources.invalid_list_layout", "resources", "invalid List layout"),
    InvalidOperationIdentity => ("collections.invalid_operation_identity", "collections", "invalid operation identity"),
    InvalidOrDuplicateRecordFieldName => ("records.invalid_or_duplicate_record_field_name", "records", "invalid or duplicate record field name"),
    InvalidOrDuplicateVariantCaseName => ("variants.invalid_or_duplicate_variant_case_name", "variants", "invalid or duplicate variant case name"),
    InvalidPairLayout => ("resources.invalid_pair_layout", "resources", "invalid Pair layout"),
    InvalidPrimitiveResourceKind => ("resources.invalid_primitive_resource_kind", "resources", "invalid primitive resource kind"),
    InvalidRegisterIdentity => ("lib.invalid_register_identity", "lib", "invalid register identity"),
    InvalidReservedOrDuplicateRecordName => ("records.invalid_reserved_or_duplicate_record_name", "records", "invalid, reserved or duplicate record name"),
    InvalidReservedOrDuplicateVariantName => ("variants.invalid_reserved_or_duplicate_variant_name", "variants", "invalid, reserved or duplicate variant name"),
    InvalidTaggedLayout => ("resources.invalid_tagged_layout", "resources", "invalid tagged layout"),
    InvalidTaskOperationDimensions => ("lib.invalid_task_operation_dimensions", "lib", "invalid task operation dimensions"),
    InvalidTaskResultGraphType => ("resources.invalid_task_result_graph_type", "resources", "invalid task result graph type"),
    InvalidTypeName => ("resources.invalid_type_name", "resources", "invalid type name"),
    InvalidTypePattern => ("resources.invalid_type_pattern", "resources", "invalid type pattern"),
    JsonIssueCasesMustBeNullary => ("data.json_issue_cases_must_be_nullary", "data", "JsonIssue cases must be nullary"),
    LinkedVerificationRequiresSourceSnapshots => ("metadata.linked_verification_requires_source_snapshots", "metadata", "linked verification requires source snapshots"),
    ListLinkIsMissing => ("metadata.list_link_is_missing", "metadata", "List link is missing"),
    ListRequiresTaggedLayout => ("metadata.list_requires_tagged_layout", "metadata", "List requires tagged layout"),
    LogicalNotNeedsBool => ("lib.logical_not_needs_bool", "lib", "logical not needs Bool"),
    LossyResourceOperationCannotDiscardAffineContents => ("resources.lossy_resource_operation_cannot_discard_affine_contents", "resources", "lossy resource operation cannot discard affine contents"),
    ManagedExitValueWasReclaimedByItsAllocationScope => ("allocation.managed_exit_value_was_reclaimed_by_its_allocation_scope", "allocation", "managed exit value was reclaimed by its allocation scope"),
    ManagedOperandWasReclaimedByItsAllocationScope => ("allocation.managed_operand_was_reclaimed_by_its_allocation_scope", "allocation", "managed operand was reclaimed by its allocation scope"),
    MissingResourceOwner => ("resource_flow.missing_resource_owner", "resource_flow", "resource register has no owner"),
    NarrativeExplanationCountExceeded => ("lib.narrative_explanation_count_exceeded", "lib", "narrative explanation count exceeded"),
    NarrativeExplanationTextBudgetOrContentIsInvalid => ("lib.narrative_explanation_text_budget_or_content_is_invalid", "lib", "narrative explanation text budget or content is invalid"),
    NarrativeRoleFieldLayoutMismatch => ("metadata.narrative_role_field_layout_mismatch", "metadata", "narrative role field layout mismatch"),
    NarrativeRoleRequiresARecord => ("metadata.narrative_role_requires_a_record", "metadata", "narrative role requires a record"),
    NegationNeedsANumericOperand => ("lib.negation_needs_a_numeric_operand", "lib", "negation needs a numeric operand"),
    NullaryTreeCaseHasAPayload => ("data.nullary_tree_case_has_a_payload", "data", "nullary tree case has a payload"),
    NullaryVariantHasNoPayload => ("lib.nullary_variant_has_no_payload", "lib", "nullary variant has no payload"),
    OpaqueRuntimeRepresentationIsPrivate => ("metadata.opaque_runtime_representation_is_private", "metadata", "opaque runtime representation is private"),
    OperandDefinitionDoesNotDominateItsUse => ("lib.operand_definition_does_not_dominate_its_use", "lib", "operand definition does not dominate its use"),
    OperationDoesNotBelongToDynamicTrees => ("data.operation_does_not_belong_to_dynamic_trees", "data", "operation does not belong to dynamic trees"),
    OrderedComparisonNeedsIntNumberOrString => ("lib.ordered_comparison_needs_int_number_or_string", "lib", "ordered comparison needs Int, Number, or String"),
    OrderedEntriesRequireOrderedKeys => ("collections.ordered_entries_require_ordered_keys", "collections", "ordered entries require ordered keys"),
    OrderedValuesRequireOrderedElements => ("collections.ordered_values_require_ordered_elements", "collections", "ordered values require ordered elements"),
    OriginIsAbsentFromCompilationSourceMap => ("lib.origin_is_absent_from_compilation_source_map", "lib", "origin is absent from compilation source map"),
    PairLayoutRequired => ("metadata.pair_layout_required", "metadata", "Pair layout required"),
    ParameterTypeMismatch => ("lib.parameter_type_mismatch", "lib", "parameter type mismatch"),
    ProductTypeRoleRequiresARecord => ("metadata.product_type_role_requires_a_record", "metadata", "product type role requires a record"),
    RecordFieldArityMismatch => ("lib.record_field_arity_mismatch", "lib", "record field arity mismatch"),
    RecordFieldBelongsToAnotherSourceRevision => ("records.record_field_belongs_to_another_source_revision", "records", "record field belongs to another source revision"),
    RecordFieldNameBudgetExceeded => ("records.record_field_name_budget_exceeded", "records", "record field name budget exceeded"),
    RecordFieldTypeMismatch => ("lib.record_field_type_mismatch", "lib", "record field type mismatch"),
    RecordLayoutDimensionsExceeded => ("records.record_layout_dimensions_exceeded", "records", "record layout dimensions exceeded"),
    RecordLayoutDoesNotMatchItsFunctionalRole => ("metadata.record_layout_does_not_match_its_functional_role", "metadata", "record layout does not match its functional role"),
    RecordProjectionTypeMismatch => ("lib.record_projection_type_mismatch", "lib", "record projection type mismatch"),
    RecordSchemaBudgetExceeded => ("records.record_schema_budget_exceeded", "records", "record schema budget exceeded"),
    RecordTypeBudgetExceeded => ("records.record_type_budget_exceeded", "records", "record type budget exceeded"),
    RegisterBelongsToAnotherSourceRevision => ("lib.register_belongs_to_another_source_revision", "lib", "register belongs to another source revision"),
    RegisterDefinedMoreThanOnce => ("lib.register_defined_more_than_once", "lib", "register defined more than once"),
    RegisterLacksADefinition => ("lib.register_lacks_a_definition", "lib", "register lacks a definition"),
    ResourceArityMismatch => ("resources.resource_arity_mismatch", "resources", "resource arity mismatch"),
    ResourceBorrowSummaryBudgetExceeded => ("resource_flow.resource_borrow_summary_budget_exceeded", "resource_flow", "resource borrow summary budget exceeded"),
    ResourceCaseCountMismatch => ("resources.resource_case_count_mismatch", "resources", "resource case count mismatch"),
    ResourceCaseMismatch => ("resources.resource_case_mismatch", "resources", "resource case mismatch"),
    ResourceCaseTestUsesAMovedOwner => ("resource_flow.resource_case_test_uses_a_moved_owner", "resource_flow", "resource case test uses a moved owner"),
    ResourceFieldCountMismatch => ("resources.resource_field_count_mismatch", "resources", "resource field count mismatch"),
    ResourceFieldMismatch => ("resources.resource_field_mismatch", "resources", "resource field mismatch"),
    ResourceFlowBudgetExceeded => ("resource_flow.resource_flow_budget_exceeded", "resource_flow", "resource flow budget exceeded"),
    ResourceGenericTypeMismatch => ("resources.resource_generic_type_mismatch", "resources", "resource generic type mismatch"),
    ResourceGraphBudgetExceeded => ("resources.resource_graph_budget_exceeded", "resources", "resource graph budget exceeded"),
    ResourceOperationExceedsFunctionEffects => ("collections.resource_operation_exceeds_function_effects", "collections", "resource operation exceeds function effects"),
    ResourceOwnerHasMoved => ("resource_flow.resource_owner_has_moved", "resource_flow", "resource owner has moved"),
    ResourceOwnerOverwrittenWithoutConsumption => ("resource_flow.resource_owner_overwritten_without_consumption", "resource_flow", "resource owner overwritten without consumption"),
    ResourceOwnerRemainsLiveAtFunctionExit => ("resource_flow.resource_owner_remains_live_at_function_exit", "resource_flow", "resource owner remains live at function exit"),
    ResourceOwnerUsedAfterMoveOrClose => ("resource_flow.resource_owner_used_after_move_or_close", "resource_flow", "resource owner used after move or close"),
    ResourceProjectionBudgetExceeded => ("resource_flow.resource_projection_budget_exceeded", "resource_flow", "resource projection budget exceeded"),
    ResourceProjectionFollowsAMovedOwner => ("resource_flow.resource_projection_follows_a_moved_owner", "resource_flow", "resource projection follows a moved owner"),
    ResourceRoleOrArityMismatch => ("resources.resource_role_or_arity_mismatch", "resources", "resource role or arity mismatch"),
    ResourceType => ("resources.resource_type", "resources", "resource operation expected another type"),
    ResourceTypeBudgetExceeded => ("resources.resource_type_budget_exceeded", "resources", "resource type budget exceeded"),
    ResourceViewFollowsAMovedOwner => ("resource_flow.resource_view_follows_a_moved_owner", "resource_flow", "resource view follows a moved owner"),
    ResourceViewHasNoLivePayload => ("resource_flow.resource_view_has_no_live_payload", "resource_flow", "resource view has no live payload"),
    ReturnTypeMismatch => ("lib.return_type_mismatch", "lib", "return type mismatch"),
    ReusableClosureCannotCaptureAnAffineOwner => ("metadata.reusable_closure_cannot_capture_an_affine_owner", "metadata", "reusable closure cannot capture an affine owner"),
    ReusableResourceCannotContainAnAffineOwner => ("resources.reusable_resource_cannot_contain_an_affine_owner", "resources", "reusable resource cannot contain an affine owner"),
    RuleReportingFieldsRequireStringIdentityAndTextExplanation => ("metadata.rule_reporting_fields_require_string_identity_and_text_explanation", "metadata", "rule reporting fields require String identity and Text explanation"),
    RuleMetadataIdentityOrSubjectIsInvalid => ("metadata.rule_metadata_identity_or_subject_is_invalid", "metadata", "rule metadata identity or concrete subject is invalid"),
    SemanticArgumentOriginAbsentFromSourceMap => ("lib.semantic_argument_origin_absent_from_source_map", "lib", "semantic argument origin absent from source map"),
    SemanticFactCountExceeded => ("lib.semantic_fact_count_exceeded", "lib", "semantic fact count exceeded"),
    SemanticFactDefinitionAbsentFromSourceMap => ("lib.semantic_fact_definition_absent_from_source_map", "lib", "semantic fact definition absent from source map"),
    SemanticFactOriginAbsentFromSourceMap => ("lib.semantic_fact_origin_absent_from_source_map", "lib", "semantic fact origin absent from source map"),
    SemanticFactTextBudgetOrContentIsInvalid => ("lib.semantic_fact_text_budget_or_content_is_invalid", "lib", "semantic fact text budget or content is invalid"),
    SetElementsMustSupportStructuralEquality => ("metadata.set_elements_must_support_structural_equality", "metadata", "Set elements must support structural equality"),
    SizeRequiresListSetOrDictionary => ("collections.size_requires_list_set_or_dictionary", "collections", "size requires List, Set or Dictionary"),
    SortRequiresOrderedKeys => ("collections.sort_requires_ordered_keys", "collections", "sort requires ordered keys"),
    SourceLocation => ("sources.source_location", "sources", "invalid source location"),
    StringConstantExceedsValueBudget => ("lib.string_constant_exceeds_value_budget", "lib", "String constant exceeds value budget"),
    TaggedLayoutDoesNotMatchItsFunctionalRole => ("metadata.tagged_layout_does_not_match_its_functional_role", "metadata", "tagged layout does not match its functional role"),
    TaggedTypeRoleRequiresAVariant => ("metadata.tagged_type_role_requires_a_variant", "metadata", "tagged type role requires a variant"),
    TailReturnTypeMismatch => ("lib.tail_return_type_mismatch", "lib", "tail return type mismatch"),
    TaskBatchRequiresThreeArguments => ("resources.task_batch_requires_three_arguments", "resources", "task batch requires three arguments"),
    TaskDispatcherAcceptsOneClosure => ("collections.task_dispatcher_accepts_one_closure", "collections", "task dispatcher accepts one closure"),
    TaskListAndCallableDispatcherDiffer => ("resources.task_list_and_callable_dispatcher_differ", "resources", "task list and callable dispatcher differ"),
    TaskOperationRequiresAllCallbackEffects => ("lib.task_operation_requires_all_callback_effects", "lib", "task operation requires all callback effects"),
    TaskResultContainsATaskLocalResource => ("resources.task_result_contains_a_task_local_resource", "resources", "task result contains a task-local resource"),
    TaskResultTypeBudgetExceeded => ("resources.task_result_type_budget_exceeded", "resources", "task result type budget exceeded"),
    TemporalProjectionRequiresDurationOrInstant => ("resources.temporal_projection_requires_duration_or_instant", "resources", "temporal projection requires Duration or Instant"),
    TreeCarrierRequiresRecordLayout => ("data.tree_carrier_requires_record_layout", "data", "tree carrier requires record layout"),
    TreeCaseNeedsAVariant => ("data.tree_case_needs_a_variant", "data", "tree case needs a variant"),
    TreeFieldIsMissing => ("data.tree_field_is_missing", "data", "tree field is missing"),
    TreeFieldNeedsARecord => ("data.tree_field_needs_a_record", "data", "tree field needs a record"),
    TreePayloadIsMissing => ("data.tree_payload_is_missing", "data", "tree payload is missing"),
    TypeMetadataLabelBudgetOrContentIsInvalid => ("metadata.type_metadata_label_budget_or_content_is_invalid", "metadata", "type metadata label budget or content is invalid"),
    TypeMetadataRequiresADeclaredNominalIdentity => ("metadata.type_metadata_requires_a_declared_nominal_identity", "metadata", "type metadata requires a declared nominal identity"),
    TypePatternBudgetExceeded => ("resources.type_pattern_budget_exceeded", "resources", "type pattern budget exceeded"),
    UnclosedTypeArgument => ("resources.unclosed_type_argument", "resources", "unclosed type argument"),
    UnclosedTypePattern => ("resources.unclosed_type_pattern", "resources", "unclosed type pattern"),
    UndefinedOperand => ("lib.undefined_operand", "lib", "undefined operand"),
    UnexpectedClosingDelimiter => ("resources.unexpected_closing_delimiter", "resources", "unexpected closing delimiter"),
    UnknownCollectionOperation => ("collections.unknown_collection_operation", "collections", "unknown collection operation"),
    UnknownEffectBit => ("lib.unknown_effect_bit", "lib", "unknown effect bit"),
    UnknownNominalTypeInFunction => ("lib.unknown_nominal_type_in_function", "lib", "unknown nominal type in function"),
    UnknownNormalizedTypeRole => ("metadata.unknown_normalized_type_role", "metadata", "unknown normalized type role"),
    UnknownOrAmbiguousResourceGraphKind => ("resources.unknown_or_ambiguous_resource_graph_kind", "resources", "unknown or ambiguous resource graph kind"),
    UnknownRecordConstructionLayout => ("lib.unknown_record_construction_layout", "lib", "unknown record construction layout"),
    UnknownRecordFieldIndex => ("lib.unknown_record_field_index", "lib", "unknown record field index"),
    UnknownRecordFieldType => ("records.unknown_record_field_type", "records", "unknown record field type"),
    UnknownResourceKind => ("resources.unknown_resource_kind", "resources", "unknown resource kind"),
    UnknownResourceOperation => ("resources.unknown_resource_operation", "resources", "unknown resource operation"),
    UnknownResourceType => ("resources.unknown_resource_type", "resources", "unknown resource type"),
    UnknownTaskDispatcher => ("collections.unknown_task_dispatcher", "collections", "unknown task dispatcher"),
    UnknownTreeCarrierRole => ("data.unknown_tree_carrier_role", "data", "unknown tree carrier role"),
    UnknownVariantCase => ("lib.unknown_variant_case", "lib", "unknown variant case"),
    UnknownVariantConstructionCase => ("lib.unknown_variant_construction_case", "lib", "unknown variant construction case"),
    UnknownVariantPayloadType => ("variants.unknown_variant_payload_type", "variants", "unknown variant payload type"),
    UnreachableAllocationScopeBlock => ("allocation.unreachable_allocation_scope_block", "allocation", "unreachable allocation scope block"),
    UnreachableCoreBlock => ("lib.unreachable_core_block", "lib", "unreachable core block"),
    ConceptTemplateMismatch => ("concepts.concept_template_mismatch", "concepts", "generated helper differs from its canonical recipe"),
    ConceptProfileRequired => ("concepts.concept_profile_required", "concepts", "concept metadata requires the complete concept verification profile"),
    ConceptBudgetExceeded => ("concepts.concept_budget_exceeded", "concepts", "concept metadata or verification exceeded its budget"),
    ConceptFunctionOriginsIncomplete => ("concepts.concept_function_origins_incomplete", "concepts", "every function requires one checked origin"),
    ConceptGeneratedRecipeUnavailable => ("concepts.concept_generated_recipe_unavailable", "concepts", "this generated recipe requires its canonical template verifier"),
    ConceptSemanticRowsIncomplete => ("concepts.concept_semantic_rows_incomplete", "concepts", "every aggregate requires complete concept semantics"),
    ConceptSourceTypeMissing => ("concepts.concept_source_type_missing", "concepts", "source type declaration is absent from the ownership table"),
    ConceptSourceTypeMismatch => ("concepts.concept_source_type_mismatch", "concepts", "source layout differs from its collected declaration"),
    ConceptMemberAccessMismatch => ("concepts.concept_member_access_mismatch", "concepts", "representation access and construction facts are inconsistent"),
    ConceptCatalogIdentityInvalid => ("concepts.concept_catalog_identity_invalid", "concepts", "concept semantics require an admitted catalog or source type identity"),
    ConceptSelectedKeyMismatch => ("concepts.concept_selected_key_mismatch", "concepts", "selected comparison key differs from its source signature or owner"),
    ConceptSourceMapMismatch => ("concepts.concept_source_map_mismatch", "concepts", "concept ownership must retain the exact program source snapshots"),
    ConceptDuplicateFunctionOrigin => ("concepts.concept_duplicate_function_origin", "concepts", "source specialization and derivation identity is duplicated"),
    ConceptSafetyMismatch => ("concepts.concept_safety_mismatch", "concepts", "concrete safety differs from the complete stored representation"),
    ConceptPlanInvalid => ("concepts.concept_plan_invalid", "concepts", "comparison plan differs from its concrete semantic contract"),
    ConceptPlansIncomplete => ("concepts.concept_plans_incomplete", "concepts", "every concrete type requires equality and order plan rows"),
    ConceptPlanDuplicate => ("concepts.concept_plan_duplicate", "concepts", "comparison plan identity is duplicated or names an unknown type"),
    ConceptSelectedCycle => ("concepts.concept_selected_cycle", "concepts", "comparison key result contains a selected comparison cycle"),
    ConceptRepresentationAccessDenied => ("concepts.concept_representation_access_denied", "concepts", "this function cannot access the type representation"),
    ConceptComparisonUnsupported => ("concepts.concept_comparison_unsupported", "concepts", "this concrete type does not support the requested comparison"),
    ConceptRawComparisonBypass => ("concepts.concept_raw_comparison_bypass", "concepts", "selected comparison requires its verified generated helper"),
    SourceOwnershipBudgetExceeded => ("source_ownership.source_ownership_budget_exceeded", "source_ownership", "source ownership admission exceeded its budget"),
    InvalidSourceOwner => ("source_ownership.invalid_source_owner", "source_ownership", "source owner identity is invalid"),
    InvalidResolvedSourceGraph => ("source_ownership.invalid_resolved_source_graph", "source_ownership", "resolved source graph is invalid"),
    InvalidResolvedSourceContent => ("source_ownership.invalid_resolved_source_content", "source_ownership", "resolved source content is invalid"),
    InvalidResolvedSourceMapping => ("source_ownership.invalid_resolved_source_mapping", "source_ownership", "resolved source mapping differs from its admitted content"),
    InvalidEquivalentSource => ("source_ownership.invalid_equivalent_source", "source_ownership", "physical source does not match its admitted representative"),
    CoreCatalogCannotOwnSource => ("source_ownership.core_catalog_cannot_own_source", "source_ownership", "core catalog identities cannot own authored source"),
    InvalidSourceDeclarationIdentity => ("source_ownership.invalid_source_declaration_identity", "source_ownership", "source declaration kind or name identity is invalid"),
    InvalidSourceDeclarationSpan => ("source_ownership.invalid_source_declaration_span", "source_ownership", "source declaration requires a nonempty original range"),
    SourceContentDigestMismatch => ("source_ownership.source_content_digest_mismatch", "source_ownership", "source content does not match its declared digest"),
    SourceDeclarationOwnerMismatch => ("source_ownership.source_declaration_owner_mismatch", "source_ownership", "source declaration belongs to a different module"),
    DuplicateSourceOwnership => ("source_ownership.duplicate_source_ownership", "source_ownership", "source snapshot has more than one ownership entry"),
    DuplicateSourceModuleOwner => ("source_ownership.duplicate_source_module_owner", "source_ownership", "canonical module has more than one source owner"),
    DuplicateSourceDeclaration => ("source_ownership.duplicate_source_declaration", "source_ownership", "source declaration identity is duplicated"),
    SourceFunctionDeclarationMissing => ("source_ownership.source_function_declaration_missing", "source_ownership", "source function declaration is absent from the ownership table"),
    SourceFunctionDeclarationMismatch => ("source_ownership.source_function_declaration_mismatch", "source_ownership", "source function origin differs from its collected declaration"),
    SourceFunctionDerivationMismatch => ("source_ownership.source_function_derivation_mismatch", "source_ownership", "source function derivation differs from its original source region"),
    SourceFunctionTypeArgumentInvalid => ("source_ownership.source_function_type_argument_invalid", "source_ownership", "source function origin contains an invalid concrete type argument"),
    VariantCaseBelongsToAnotherSourceRevision => ("variants.variant_case_belongs_to_another_source_revision", "variants", "variant case belongs to another source revision"),
    VariantFlowAnalysisBudgetExceeded => ("variants.variant_flow_analysis_budget_exceeded", "variants", "variant flow analysis budget exceeded"),
    VariantLayoutDimensionsExceeded => ("variants.variant_layout_dimensions_exceeded", "variants", "variant layout dimensions exceeded"),
    VariantOperationNominalTypeMismatch => ("lib.variant_operation_nominal_type_mismatch", "lib", "variant operation nominal type mismatch"),
    VariantPayloadArityOrTypeMismatch => ("lib.variant_payload_arity_or_type_mismatch", "lib", "variant payload arity or type mismatch"),
    VariantPayloadRequiresAnEstablishedCase => ("variants.variant_payload_requires_an_established_case", "variants", "variant payload requires an established case"),
    VariantSchemaBudgetExceeded => ("variants.variant_schema_budget_exceeded", "variants", "variant schema budget exceeded"),
    VariantTypeBudgetExceeded => ("variants.variant_type_budget_exceeded", "variants", "variant type budget exceeded"),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    pub check: Check,
    pub span: Option<Span>,
    pub subject: Option<String>,
    pub expected: Option<String>,
    pub observed: Option<String>,
    pub budget: Option<(String, usize, usize)>,
}
impl super::VerificationError {
    pub fn new(check: Check) -> Self {
        Self(
            check.description().into(),
            Box::new(Evidence {
                check,
                span: None,
                subject: None,
                expected: None,
                observed: None,
                budget: None,
            }),
        )
    }
    pub fn at(mut self, span: Span) -> Self {
        self.1.span.get_or_insert(span);
        self
    }
    pub fn in_function(mut self, name: &str) -> Self {
        self.0 = format!("{name}: {}", self.0);
        self.1.subject.get_or_insert_with(|| name.into());
        self
    }
    pub fn subject(mut self, subject: impl Into<String>) -> Self {
        self.1.subject = Some(subject.into());
        self
    }
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.0 = detail.into();
        self
    }
    pub fn types(mut self, expected: impl Into<String>, observed: impl Into<String>) -> Self {
        self.1.expected = Some(expected.into());
        self.1.observed = Some(observed.into());
        self
    }
    pub fn budget(mut self, resource: &str, maximum: usize, observed: usize) -> Self {
        self.1.budget = Some((resource.into(), maximum, observed));
        self
    }
    pub fn diagnostic(&self) -> Diagnostic {
        let mut e = Explanation::new(if self.1.budget.is_some() {
            Reason::BackendLimit
        } else {
            Reason::CoreVerification
        });
        e.fact(
            FactValue::Operation("verify compiled program".into()),
            self.1.span,
        );
        e.fact(
            FactValue::Invariant {
                phase: self.1.check.phase().into(),
                check: self.1.check.id().into(),
                subject: self.1.subject.clone(),
                expected: self.1.expected.clone(),
                observed: self.1.observed.clone(),
            },
            self.1.span,
        );
        e.fact(
            FactValue::Requirement {
                rule: "R068".into(),
                detail: self.1.check.description().into(),
            },
            self.1.span,
        );
        if let Some((name, maximum, observed)) = &self.1.budget {
            e.fact(
                FactValue::Budget {
                    name: name.clone(),
                    maximum: Some(*maximum as u64),
                    observed: Some(*observed as u64),
                },
                self.1.span,
            );
        }
        let headline = if let Some((name, maximum, observed)) = &self.1.budget {
            format!(
                "The compiled program requires {observed} {name}; the supported limit is {maximum}."
            )
        } else {
            "Rava could not verify the compiled form of this program.".into()
        };
        let mut d = Diagnostic::error("E_CORE", headline).explained(e);
        d.rule = Some("R068");
        if let Some(span) = self.1.span {
            d.labels.push(Label {
                span,
                primary: true,
                message: "This source produced the affected compiled code.".into(),
            });
        }
        d.notes.push(format!("Compiler check: {}.", self.0));
        d.notes.push(if self.1.budget.is_some() { "Reduce this program's type or function expansion, or split the operation into smaller parts." } else { "Keep this program and report the failure to the Rava compiler project." }.into());
        d
    }
}
