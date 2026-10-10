//! Documentation examples check against one immutable public dependency graph.
use super::{
    export::{ExampleChecker, ExampleInput},
    parser::ExampleMode,
};
use rava_compiler::{
    metadata::{self, View},
    package::Package,
};
use rava_source::{
    Diagnostic,
    diagnostic::{Explanation, FactValue, Reason},
    identity::SymbolKind,
};

pub struct PackageExamples<'a> {
    package: &'a Package,
}
impl<'a> PackageExamples<'a> {
    pub fn new(package: &'a Package) -> Self {
        Self { package }
    }
}
impl ExampleChecker for PackageExamples<'_> {
    fn check(&mut self, input: &ExampleInput) -> Result<(), Vec<Diagnostic>> {
        if input.example.mode == ExampleMode::Illustrative {
            return Ok(());
        }
        let package = self.package.with_example(input.generated.clone())?;
        let checked = metadata::checked_package(&package, View::Public)?;
        if input.example.mode == ExampleMode::Check {
            return Ok(());
        }
        let main = checked.declarations.iter().find(|d| {
            d.key.kind == SymbolKind::Function
                && d.key.name == ["main"]
                && d.declaration.is_some_and(|at| {
                    at.file() == input.generated.file()
                        && at.revision() == input.generated.revision()
                })
        });
        let Some(main) = main else {
            return Err(vec![failure(input)]);
        };
        match main.test.as_ref() {
            Some(Ok(test)) if test.parameters.is_empty() && test.effects.is_empty() => Ok(()),
            Some(Err(diagnostic)) => Err(vec![diagnostic.clone()]),
            _ => Err(vec![failure(input)]),
        }
    }
}
fn failure(input: &ExampleInput) -> Diagnostic {
    let at = input.generated.span(0..0).expect("generated source start");
    let detail = "A test example needs one pure, monomorphic, zero-parameter main returning an accepted assertion.";
    let mut explanation = Explanation::new(Reason::TestEntry);
    explanation.fact(
        FactValue::Requirement {
            rule: "Design 59 documentation test entry".into(),
            detail: detail.into(),
        },
        Some(at),
    );
    Diagnostic::at("E_TEST", "Design 59", detail, at).explained(explanation)
}
