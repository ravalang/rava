//! One checked launch descriptor consumed by native, reference and host selection.
use crate::{
    FunctionId, Type, TypeRole, VerifiedProgram,
    resources::{Pattern, Schema},
};
use rava_source::{Diagnostic, Span, diagnostic::entry};

pub const GRANTS: &[&str] = &[
    "FileRead",
    "FileWrite",
    "State",
    "Clock",
    "Console",
    "ApplicationUrls",
    "ProviderGrant",
    "TaskAuthority",
];
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Arguments,
    Grant(String),
}
#[derive(Clone, Debug)]
pub struct Parameter {
    pub label: String,
    pub nominal_type: Type,
    pub source: Input,
    pub span: Span,
}
#[derive(Clone, Debug)]
pub struct Entry {
    pub function: FunctionId,
    pub parameters: Vec<Parameter>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Assertion {
    Bool,
    Rule,
    Assessment,
}
#[derive(Clone, Debug)]
pub struct TestEntry {
    pub entry: Entry,
    pub result: Type,
    pub assertion: Assertion,
}

fn test_entry_error(span: Span, message: &str) -> Diagnostic {
    use rava_source::diagnostic::{Explanation, FactValue, Reason};
    let mut explanation = Explanation::new(Reason::TestEntry);
    explanation.fact(
        FactValue::Requirement {
            rule: "R068".into(),
            detail: message.into(),
        },
        Some(span),
    );
    Diagnostic::at("E_TEST", "R068", message, span).explained(explanation)
}
impl VerifiedProgram {
    /// Independently check the concrete assertion boundary after specialization.
    pub fn selected_test_entry(&self) -> Result<TestEntry, Diagnostic> {
        let entry = self.selected_entry()?;
        let function = &self.functions()[entry.function.0];
        if entry
            .parameters
            .iter()
            .any(|p| p.source == Input::Arguments)
        {
            return Err(test_entry_error(
                function.span,
                "A test accepts capability grants, not application arguments.",
            ));
        }
        let result = function.result_type;
        let kind = result.native_kind();
        if crate::resources::contains_affine(self, kind).map_err(|e| e.diagnostic())? {
            return Err(test_entry_error(
                function.span,
                "A test result cannot retain an affine resource.",
            ));
        }
        let assertion = if result == Type::Bool {
            Some(Assertion::Bool)
        } else {
            match Schema::role(self, kind) {
                r if r == TypeRole::Assessment as u8 => Some(Assertion::Assessment),
                r if r == TypeRole::Outcome as u8 => {
                    let cases = Schema::cases(self, kind).unwrap_or_default();
                    if cases.len() == 2 {
                        match (cases[0].1, cases[1].1) {
                            (Some(success), Some(failure))
                                if Schema::role(self, success) == TypeRole::Validated as u8
                                    && Schema::role(self, failure)
                                        == TypeRole::RuleViolation as u8 =>
                            {
                                let left = Schema::fields(self, success).unwrap_or_default();
                                let right = Schema::fields(self, failure).unwrap_or_default();
                                (left.first().map(|f| f.1) == right.first().map(|f| f.1))
                                    .then_some(Assertion::Rule)
                            }
                            _ => None,
                        }
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
        .ok_or_else(|| {
            test_entry_error(
                function.span,
                "A test must return Bool, a checked rule Outcome, or Assessment.",
            )
        })?;
        Ok(TestEntry {
            entry,
            result,
            assertion,
        })
    }
    pub fn selected_entry(&self) -> Result<Entry, Diagnostic> {
        let function = self.entry().ok_or_else(entry::missing)?;
        let main = &self.functions()[function.0];
        let mut parameters = Vec::new();
        let mut invalid = Vec::new();
        let mut arguments = false;
        for p in &main.parameters {
            let role = Schema::role(self, p.ty.native_kind());
            let source = if role == TypeRole::Arguments as u8 {
                if arguments
                    || crate::standard::validate_pattern(
                        self,
                        &Pattern::parse("Rava.Arguments.Arguments"),
                        p.ty.native_kind(),
                    )
                    .is_err()
                {
                    None
                } else {
                    arguments = true;
                    Some(Input::Arguments)
                }
            } else if GRANTS.contains(&self.type_name(p.ty))
                && crate::resources::validate_shape(self, p.ty.native_kind()).is_ok()
            {
                Some(Input::Grant(self.type_name(p.ty).into()))
            } else if let Some(carrier) = crate::standard::carrier_role(role)
                .filter(|carrier| rava_source::extensions::grant_kind(carrier.public).is_some())
                && crate::standard::validate_pattern(
                    self,
                    &Pattern::parse(carrier.public),
                    p.ty.native_kind(),
                )
                .is_ok()
            {
                // A bundled grant carrier, such as Rava.Environment's grant.
                Some(Input::Grant(carrier.public.into()))
            } else {
                None
            };
            match source {
                Some(source) => parameters.push(Parameter {
                    label: p.label.clone(),
                    nominal_type: p.ty,
                    source,
                    span: p.span,
                }),
                None => invalid.push((p.label.clone(), self.type_name(p.ty).into(), p.span)),
            }
        }
        if !invalid.is_empty() {
            let mut accepted = GRANTS.to_vec();
            accepted.extend(
                crate::standard::CARRIERS
                    .iter()
                    .filter(|carrier| rava_source::extensions::grant_kind(carrier.public).is_some())
                    .map(|carrier| carrier.public),
            );
            accepted.push("one imported Arguments");
            return Err(entry::parameters(&invalid, &accepted));
        }
        Ok(Entry {
            function,
            parameters,
        })
    }
}
