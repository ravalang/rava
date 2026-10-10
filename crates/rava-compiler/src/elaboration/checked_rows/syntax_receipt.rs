//! Retained syntax storage for complete originals borrowed by several source rows.
use super::{calls_storage, storage::RetainedSize, syntax_storage};
use rava_source::{Diagnostic, SourceSnapshot};
use rava_syntax::CompleteModule;

pub(crate) struct SyntaxReceipt {
    pub(crate) heap_bytes: usize,
    pub(crate) peak_bytes: usize,
}

/// Inline CompleteModule storage is admitted by the containing inventory entry.
pub(crate) fn complete_syntax_receipt(
    module: &CompleteModule,
    source: &SourceSnapshot,
    maximum: usize,
) -> Result<SyntaxReceipt, Diagnostic> {
    let at = source.span(0..0).expect("original start");
    if !module.belongs_to(source) {
        return Err(super::interface_concepts::reference_failure(
            "complete source syntax",
            "The complete syntax must retain its original source identity.",
            at,
        ));
    }
    original_module_receipt(module.module(), source, maximum)
}

/// RowRoutes already binds this complete borrowed module to its exact capture.
pub(crate) fn original_module_receipt(
    module: &rava_syntax::Module,
    source: &SourceSnapshot,
    maximum: usize,
) -> Result<SyntaxReceipt, Diagnostic> {
    let at = source.span(0..0).expect("original start");
    let fragments = |fragment: &rava_source::SourceFragment| {
        source
            .slice(fragment.span())
            .is_ok_and(|text| std::ptr::eq(text, fragment.text()))
    };
    let mut size = RetainedSize::new(maximum, at, &fragments);
    syntax_storage::add_module(module, &mut size)?;
    Ok(SyntaxReceipt {
        heap_bytes: size.bytes(),
        peak_bytes: size.peak_bytes(),
    })
}

/// Counts the owned local linker result beside captured originals and imported stores.
pub(crate) fn linked_row_receipt(
    module: &rava_syntax::Module,
    calls: &crate::standard_intrinsics::Calls,
    originals: &[crate::package::interface::common::CommonSource<'_>],
    maximum: usize,
) -> Result<SyntaxReceipt, Diagnostic> {
    let at = originals[0]
        .source
        .span(0..0)
        .expect("local original start");
    let fragments = |fragment: &rava_source::SourceFragment| {
        originals.iter().any(|original| {
            original
                .source
                .slice(fragment.span())
                .is_ok_and(|text| std::ptr::eq(text, fragment.text()))
        })
    };
    let mut size = RetainedSize::new(maximum, at, &fragments);
    size.add(
        std::mem::size_of::<rava_syntax::Module>()
            + std::mem::size_of::<crate::standard_intrinsics::Calls>(),
    )?;
    syntax_storage::add_module(module, &mut size)?;
    calls_storage::add_calls(calls, &mut size, &|presentation| {
        super::RowAuthorities {
            originals,
            graph: None,
            example_imports: None,
        }
        .presentation(calls, presentation, at)
    })?;
    calls_storage::add_original_wrappers(calls, originals, &mut size)?;
    Ok(SyntaxReceipt {
        heap_bytes: size.bytes(),
        peak_bytes: size.peak_bytes(),
    })
}

#[cfg(test)]
mod tests;
