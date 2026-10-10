//! Named execution checks of a previously verified core program.
use rava_source::{
    Diagnostic,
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
    BlockIndex => ("block_index", "block index"),
    BranchBoolRepresentation => ("branch_bool_representation", "branch Bool representation"),
    CallArgumentCountMismatch => ("call_argument_count_mismatch", "call argument count mismatch"),
    CallReachedScalarInstructionDispatch => ("call_reached_scalar_instruction_dispatch", "call reached scalar instruction dispatch"),
    DestinationRegisterIndex => ("destination_register_index", "destination register index"),
    EmptyExecutionStack => ("empty_execution_stack", "empty execution stack"),
    FunctionIndex => ("function_index", "function index"),
    InvalidArithmeticType => ("invalid_arithmetic_type", "invalid arithmetic type"),
    InvalidBoolValue => ("invalid_bool_value", "invalid Bool value"),
    InvalidNegationType => ("invalid_negation_type", "invalid negation type"),
    InvalidVerifiedIntegerDigit => ("invalid_verified_integer_digit", "invalid verified integer digit"),
    JumpArgumentCount => ("jump_argument_count", "jump argument count"),
    JumpTarget => ("jump_target", "jump target"),
    MissingCallerDestination => ("missing_caller_destination", "missing caller destination"),
    MissingReturningFrame => ("missing_returning_frame", "missing returning frame"),
    MissingTailCallFrame => ("missing_tail_call_frame", "missing tail-call frame"),
    NullaryPayloadRead => ("nullary_payload_read", "nullary payload read"),
    OrderedComparisonOfARecord => ("ordered_comparison_of_a_record", "ordered comparison of a record"),
    ParameterRegisterIndex => ("parameter_register_index", "parameter register index"),
    ReadOfAnUnavailableCoreRegister => ("read_of_an_unavailable_core_register", "read of an unavailable core register"),
    ReturnDestinationLacksCaller => ("return_destination_lacks_caller", "return destination lacks caller"),
    RootFrame => ("root_frame", "root frame"),
    ScopeExitBeyondFunctionFrame => ("scope_exit_beyond_function_frame", "scope exit beyond function frame"),
    TaskArgumentCount => ("task_argument_count", "task argument count"),
    UnknownFunctionIdentity => ("unknown_function_identity", "unknown function identity"),
}
impl Check {
    pub fn diagnostic(self, operation: &str) -> Diagnostic {
        let mut e = Explanation::new(Reason::CoreVerification);
        e.fact(FactValue::Operation(operation.into()), None);
        e.fact(
            FactValue::Invariant {
                phase: "reference execution".into(),
                check: self.id().into(),
                subject: Some(operation.into()),
                expected: None,
                observed: None,
            },
            None,
        );
        e.fact(
            FactValue::Requirement {
                rule: "R070".into(),
                detail: self.description().into(),
            },
            None,
        );
        let mut d = Diagnostic::error("E_CORE", format!("Rava could not execute `{operation}`."))
            .explained(e);
        d.rule = Some("R070");
        d.notes
            .push(format!("Runtime check: {}.", self.description()));
        d.notes
            .push("Keep this program and report the failure to the Rava compiler project.".into());
        d
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn execution_checks_have_distinct_identities_and_required_facts() {
        let mut ids = std::collections::BTreeSet::new();
        for check in Check::ALL {
            assert!(ids.insert(check.id()));
            check
                .diagnostic("addition")
                .explanation
                .unwrap()
                .validate()
                .unwrap();
        }
    }
}
