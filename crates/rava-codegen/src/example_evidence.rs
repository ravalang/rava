//! Emit the compiler-admitted example authority beside its paired test binding.
use super::{BuildError, VerifiedProgram, diagnostics, failure};
use std::{fmt::Write as _, mem::size_of};

pub(super) fn bytes(
    program: &VerifiedProgram,
    binding: &str,
    semantic: Option<&Vec<u8>>,
    sites: &diagnostics::Sites,
) -> Result<Option<Vec<u8>>, BuildError> {
    let Some(proof) = program.example_evidence() else {
        return Ok(None);
    };
    let mut retained = proof
        .metadata_bytes()
        .saturating_add(program.concepts().map_or(0, |concepts| {
            concepts
                .ownership()
                .metadata_bytes()
                .saturating_add(2 * size_of::<usize>())
        }));
    retained = retained.saturating_add(size_of::<diagnostics::Sites>());
    retained = retained.saturating_add(sites.bytes.capacity());
    retained = retained.saturating_add(
        sites
            .functions
            .capacity()
            .saturating_mul(size_of::<diagnostics::FunctionSites>()),
    );
    for function in &sites.functions {
        retained = retained.saturating_add(
            function
                .blocks
                .capacity()
                .saturating_mul(size_of::<diagnostics::BlockSites>()),
        );
        for block in &function.blocks {
            retained = retained.saturating_add(
                block
                    .instructions
                    .capacity()
                    .saturating_mul(size_of::<u32>()),
            );
        }
    }
    if let Some(bytes) = semantic {
        retained = retained.saturating_add(size_of::<Vec<u8>>() + bytes.capacity());
    }
    let maximum = rava_core::example_evidence::MAX_METADATA_BYTES;
    let remaining = maximum.checked_sub(retained).ok_or_else(|| {
        failure::limit(
            "native example metadata bytes",
            maximum,
            Some(retained),
            None,
        )
    })?;
    program
        .example_evidence_bytes(binding, remaining)
        .map_err(|error| {
            let span = program
                .concepts()
                .and_then(|concepts| concepts.ownership().example())
                .expect("checked example proof")
                .source()
                .span(0..0)
                .expect("checked source start");
            BuildError::from_diagnostic(error.diagnostic(span))
        })
}

pub(super) fn emit_constant(bytes: &[u8], ir: &mut String) {
    ir.push_str("declare i32 @rava_test_prepare_example_v1(ptr, i64, ptr, i64)\n");
    write!(
        ir,
        "@rava_test_example_evidence = private constant [{} x i8] c\"",
        bytes.len()
    )
    .expect("String write");
    for byte in bytes {
        write!(ir, "\\{byte:02X}").expect("String write");
    }
    ir.push_str("\"\n");
}
