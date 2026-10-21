//! Failure evidence shared by native execution and the reference engine.
#![forbid(unsafe_code)]
use super::{LimitKind, RuntimeError};
use rava_diagnostics::{Color, Sources, native::Table};
use rava_source::{
    Diagnostic, Span,
    diagnostic::{Explanation, FactValue, Reason},
};
use std::{cell::Cell, io::Write, sync::OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Native(u32),
    Source { span: Span, operation: &'static str },
}
impl RuntimeError {
    pub fn at(self, origin: Origin) -> Self {
        if matches!(self, Self::Located { .. }) {
            self
        } else {
            Self::Located {
                error: Box::new(self),
                origin,
            }
        }
    }
    pub fn underlying(&self) -> &Self {
        match self {
            Self::Located { error, .. } => error.underlying(),
            other => other,
        }
    }
    pub fn origin(&self) -> Option<Origin> {
        match self {
            Self::Located { origin, .. } => Some(*origin),
            _ => None,
        }
    }
    pub fn diagnostic(&self, code: &'static str, operation: &str) -> Diagnostic {
        if let Self::Verification(error) = self.underlying() {
            let mut d = error.diagnostic();
            d.code = code;
            if let Some(e) = &mut d.explanation {
                e.fact(FactValue::Operation(operation.into()), error.1.span);
            }
            return d;
        }
        if let Self::Launch(error) = self.underlying() {
            return error.diagnostic();
        }
        if let Self::Configuration(error) = self.underlying() {
            return error.diagnostic(code);
        }
        if let Self::Host(error) = self.underlying() {
            let mut diagnostic = error.diagnostic(code);
            let origin = match self.origin() {
                Some(Origin::Source { span, .. }) => Some(span),
                _ => None,
            };
            if let Some(e) = &mut diagnostic.explanation {
                e.fact(FactValue::Operation(operation.into()), origin);
            }
            return diagnostic;
        }
        let (reason, headline, fact) = match self.underlying() {
            Self::UninitializedFunction => (
                Reason::RuntimeInvalidFunction,
                "This function value has not been initialized.".into(),
                FactValue::Operation("function dispatch".into()),
            ),
            Self::Limit(limit) => (
                if limit.kind == LimitKind::Allocation {
                    Reason::RuntimeAllocation
                } else {
                    Reason::RuntimeLimit
                },
                if limit.kind == LimitKind::Allocation {
                    match limit.observed {
                        Some(requested) => format!(
                            "`{operation}` could not reserve {requested} {}.",
                            limit.resource
                        ),
                        None => format!("`{operation}` could not reserve {}.", limit.resource),
                    }
                } else {
                    match (limit.maximum, limit.observed) {
                        (Some(maximum), Some(observed)) => format!(
                            "`{operation}` exceeds the {} limit: {observed} required, {maximum} allowed.",
                            limit.resource
                        ),
                        (Some(maximum), None) => format!(
                            "`{operation}` exceeds the {} limit of {maximum}.",
                            limit.resource
                        ),
                        _ => format!("`{operation}` reached the {} limit.", limit.resource),
                    }
                },
                FactValue::Budget {
                    name: limit.resource.into(),
                    maximum: limit.maximum,
                    observed: limit.observed,
                },
            ),
            Self::TaskCancelled => (
                Reason::RuntimeCancellation,
                format!("This task was cancelled during `{operation}`."),
                FactValue::Requirement {
                    rule: "R058".into(),
                    detail: "Task cancellation was requested.".into(),
                },
            ),
            error => (
                Reason::RuntimeInvariant,
                format!("Rava could not continue `{operation}`."),
                FactValue::External {
                    operation: operation.into(),
                    detail: error.to_string(),
                },
            ),
        };
        let mut explanation = Explanation::new(reason);
        let origin = match self.origin() {
            Some(Origin::Source { span, .. }) => Some(span),
            _ => None,
        };
        explanation.fact(FactValue::Operation(operation.into()), origin);
        explanation.fact(fact, origin);
        if reason == Reason::RuntimeInvariant {
            let check = match self.underlying() {
                Self::InvalidHandle => "managed_handle",
                Self::MissingFrame => "allocation_frame",
                Self::InvalidDigit => "integer_digit",
                Self::InvalidKind => "native_kind",
                Self::Reentrant => "runtime_access",
                Self::Internal(check) => check.id(),
                _ => unreachable!("all other runtime errors have dedicated reasons"),
            };
            explanation.fact(
                FactValue::Invariant {
                    phase: "native execution".into(),
                    check: check.into(),
                    subject: Some(operation.into()),
                    expected: None,
                    observed: Some(self.underlying().to_string()),
                },
                origin,
            );
        }
        let mut diagnostic = Diagnostic::error(code, headline).explained(explanation);
        diagnostic.rule = Some("R070");
        if reason == Reason::RuntimeInvariant {
            diagnostic.notes.push(self.underlying().to_string());
            diagnostic.notes.push(
                "Keep this program and report the failure to the Rava compiler project.".into(),
            );
        }
        diagnostic
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Options {
    json: bool,
    color: Color,
}
static TABLE: OnceLock<Table> = OnceLock::new();
static OPTIONS: OnceLock<Options> = OnceLock::new();
thread_local! { static SITE: Cell<u32> = const {Cell::new(0)}; }
// The site of the program's last call into the bundled library: where a failure's call came from.
thread_local! { static PROGRAM_SITE: Cell<u32> = const {Cell::new(0)}; }
pub(crate) fn current() -> u32 {
    SITE.with(Cell::get)
}
pub(crate) fn replace(site: u32) -> u32 {
    SITE.with(|value| value.replace(site))
}
pub(crate) fn set(site: u32) -> Result<(), &'static str> {
    if site != 0 && TABLE.get().and_then(|t| t.site(site)).is_none() {
        return Err("The native diagnostic site is absent from the registered table.");
    }
    replace(site);
    Ok(())
}
/// The program's own call into the bundled library that is running now.
pub(crate) fn set_program(site: u32) -> Result<(), &'static str> {
    if TABLE.get().and_then(|t| t.site(site)).is_none() {
        return Err("The native diagnostic site is absent from the registered table.");
    }
    PROGRAM_SITE.with(|value| value.set(site));
    Ok(())
}
/// The program's own source, line and column of its last call into the bundled library.
pub(crate) fn program_origin() -> Option<FailureOrigin> {
    let site = PROGRAM_SITE.with(Cell::get);
    let table = TABLE.get()?;
    let found = table.site(site)?;
    Some(FailureOrigin {
        source: table.sources.get(found.source)?.name.clone(),
        line: found.start.line,
        column: found.start.scalar_column,
    })
}
/// Where the call that led to a failure came from, in the program's own source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailureOrigin {
    pub source: String,
    pub line: usize,
    pub column: usize,
}
fn options() -> Result<Options, rava_source::diagnostic::configuration::ConfigurationError> {
    use rava_source::diagnostic::configuration::ConfigurationError;
    let json = match std::env::var("RAVA_DIAGNOSTICS_FORMAT") {
        Err(std::env::VarError::NotPresent) => false,
        Ok(value) if value == "human" => false,
        Ok(value) if value == "json" => true,
        _ => {
            return Err(ConfigurationError::choice(
                "RAVA_DIAGNOSTICS_FORMAT",
                &["human", "json"],
            ));
        }
    };
    let color = match std::env::var("RAVA_DIAGNOSTICS_COLOR") {
        Err(std::env::VarError::NotPresent) => Color::Auto,
        Ok(value) => Color::parse(&value).ok_or_else(|| {
            ConfigurationError::choice("RAVA_DIAGNOSTICS_COLOR", &["auto", "always", "never"])
        })?,
        _ => {
            return Err(ConfigurationError::choice(
                "RAVA_DIAGNOSTICS_COLOR",
                &["auto", "always", "never"],
            ));
        }
    };
    Ok(Options { json, color })
}
pub(crate) fn initialize(bytes: &[u8]) -> Result<(), &'static str> {
    let options = options().unwrap_or_else(|error| {
        let d = error.diagnostic("E_CONFIG");
        let _ = std::io::stderr()
            .lock()
            .write_all(rava_diagnostics::human(&d, &Sources::default(), false).as_bytes());
        std::process::exit(2)
    });
    OPTIONS
        .set(options)
        .map_err(|_| "Native diagnostic configuration was already initialized.")?;
    TABLE
        .set(Table::decode(bytes)?)
        .map_err(|_| "Native diagnostic sites were already registered.")?;
    // Owned execution boundaries render caught panics as structured failures.
    // Unrelated host threads retain the process's previous panic handler.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !super::abi::handles_panic() {
            previous(info);
        }
    }));
    Ok(())
}
pub(crate) fn table() -> Option<&'static Table> {
    TABLE.get()
}
pub(crate) fn emit(diagnostic: &Diagnostic, site: u32) {
    let options = OPTIONS.get().copied().unwrap_or_default();
    let table = TABLE.get();
    let text = if options.json {
        let value = table.map_or_else(
            || rava_diagnostics::diagnostic_json(&Sources::default(), diagnostic),
            |t| t.json(diagnostic, site),
        );
        format!(
            "{}\n",
            serde_json::json!({"success":false,"profile":"M06-04-tasks","diagnostics":[value]})
        )
    } else if let Some(table) = table {
        table.human(diagnostic, site, options.color.stderr())
    } else {
        rava_diagnostics::human(diagnostic, &Sources::default(), options.color.stderr())
    };
    let _ = std::io::stderr().lock().write_all(text.as_bytes());
}
pub(crate) fn failure(error: &RuntimeError, code: &'static str) {
    let site = match error.origin() {
        Some(Origin::Native(site)) => site,
        _ => current(),
    };
    let operation = TABLE
        .get()
        .and_then(|t| t.site(site))
        .map_or("program launch", |s| s.operation.as_str());
    let diagnostic = error.diagnostic(code, operation);
    emit(&diagnostic, site);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_boundaries_preserve_the_first_failure_origin() {
        let error = RuntimeError::budget("integer bits", 8, Some(9))
            .at(Origin::Native(7))
            .at(Origin::Native(9));
        assert_eq!(error.origin(), Some(Origin::Native(7)));
        let d = error.diagnostic("E_HOST_RUNTIME", "times");
        assert_eq!(d.explanation.unwrap().reason, Reason::RuntimeLimit);
    }
    #[test]
    fn current_sites_are_independent_on_each_thread() {
        replace(5);
        assert_eq!(
            std::thread::spawn(|| {
                assert_eq!(current(), 0);
                replace(9);
                current()
            })
            .join()
            .unwrap(),
            9
        );
        assert_eq!(current(), 5);
        replace(0);
    }
}
