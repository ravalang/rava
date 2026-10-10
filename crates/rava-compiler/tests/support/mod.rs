use rava_core::{
    Function, RecordType, TypeMetadata, VariantType, VerificationError, VerifiedProgram,
};

pub fn reverify(
    program: &VerifiedProgram,
    functions: Vec<Function>,
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    metadata: Vec<TypeMetadata>,
) -> Result<VerifiedProgram, VerificationError> {
    rava_core::concepts::verify_with_concepts_and_rules(
        functions,
        records,
        variants,
        metadata,
        program.sources(),
        program
            .concepts()
            .expect("compiled concept profile")
            .verification_input(),
        program.rules().to_vec(),
    )
}
