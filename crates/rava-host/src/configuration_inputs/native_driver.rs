//! Pure comparison of bounded driver output with the selected native plan.
use super::{
    LoadError, check_limit,
    native_plan::{BoundCommand, BoundNativePlan},
};
use rava_source::configuration::{DriverStage, MAX_CONFIGURATION_BYTES};
use std::{mem::size_of, os::unix::ffi::OsStrExt};

mod parser;
const MAX_OUTPUT: usize = 1024 * 1024;

/// One complete trace matched this exact borrowed plan and stage.
/// Process success and physical preparation are owned by the caller.
#[derive(Debug)]
pub struct CheckedDriverTrace<'a> {
    plan: &'a BoundNativePlan<'a>,
    stage: DriverStage,
}
impl CheckedDriverTrace<'_> {
    pub fn plan(&self) -> &BoundNativePlan<'_> {
        self.plan
    }
    pub fn stage(&self) -> DriverStage {
        self.stage
    }
    pub fn metadata_bytes(&self) -> usize {
        size_of::<Self>()
    }
}

struct Comparison<'a> {
    commands: &'a [BoundCommand],
    matches: bool,
}
impl parser::Visitor for Comparison<'_> {
    fn token(&mut self, command: usize, index: usize, token: parser::Token<'_>) {
        let expected = self.commands.get(command).and_then(|command| {
            if index == 0 {
                Some(command.executable().as_os_str())
            } else {
                command.arguments().get(index - 1).map(|s| s.as_os_str())
            }
        });
        self.matches &= expected.is_some_and(|value| token.equals(value.as_bytes()));
    }
    fn end_command(&mut self, command: usize, tokens: usize) {
        self.matches &= self
            .commands
            .get(command)
            .is_some_and(|expected| expected.arguments().len() + 1 == tokens);
    }
}

/// The caller charges retained plan and raw-output capacities separately.
pub fn check_driver_trace<'a>(
    plan: &'a BoundNativePlan<'a>,
    stage: DriverStage,
    stdout: &[u8],
    stderr: &[u8],
    remaining_metadata: usize,
) -> Result<CheckedDriverTrace<'a>, LoadError> {
    check_limit(
        "native driver output bytes",
        MAX_OUTPUT,
        stdout.len().saturating_add(stderr.len()),
    )?;
    check_limit(
        "native driver trace metadata bytes",
        remaining_metadata.min(MAX_CONFIGURATION_BYTES),
        size_of::<CheckedDriverTrace<'_>>()
            + size_of::<Comparison<'_>>()
            + size_of::<parser::Scanner<'_>>(),
    )?;
    if !stdout.is_empty() {
        return Err(LoadError::Invalid("native driver emitted standard output"));
    }
    let text = std::str::from_utf8(stderr)
        .map_err(|_| LoadError::Invalid("native driver trace requires UTF-8"))?;
    let mut stages = plan
        .expanded()
        .iter()
        .filter(|value| value.stage() == stage);
    let expected = stages
        .next()
        .ok_or(LoadError::Invalid("native driver stage is absent"))?;
    if stages.next().is_some() {
        return Err(LoadError::Invalid("native driver stage is repeated"));
    }
    let mut comparison = Comparison {
        commands: expected.commands(),
        matches: true,
    };
    let commands = parser::Scanner::new(text).scan(&mut comparison)?;
    if !comparison.matches || commands != comparison.commands.len() {
        return Err(LoadError::Changed);
    }
    Ok(CheckedDriverTrace { plan, stage })
}
