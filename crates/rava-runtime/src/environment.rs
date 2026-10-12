//! `Rava.Environment`'s lookup (Design 54, section 3; Design 112, WP06): an
//! EnvironmentGrant is a role-39 carrier whose `_storage` indexes the
//! runtime's launch grants; the host holds the captured snapshot.
use super::*;
use rava_host::{EnvironmentLookup, EnvironmentValue, Grant};

/// EnvironmentIssue cases, in declaration order.
const DENIED: usize = 0;
const INVALID_NAME: usize = 1;
const INVALID_ENCODING: usize = 2;

impl Runtime {
    fn environment_issue(&mut self, out: u32, case: usize) -> Result<u64, RuntimeError> {
        let issue_kind = self.payload_kind(out, 1)?;
        let issue = self.new_variant(issue_kind, case, 0, NO_PAYLOAD)?;
        self.tagged(out, 1, issue)
    }

    /// The launch grant a carrier names, if its handle is in range; the host
    /// checks liveness, kind and generation and answers Denied otherwise.
    fn environment_grant(&self, value: u64, kind: u32) -> Option<Grant> {
        self.grant_of_value(value, kind)
    }

    pub(super) fn environment_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::environment::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
        self.tick()?;
        if code == 387 {
            return self.narrow_environment(args, out);
        }
        let ((name, _), (grant, grant_kind)) = (args[0], args[1]);
        let lookup = match self.environment_grant(grant, grant_kind) {
            Some(grant) => self.host.environment_value(grant, self.get_string(name)?),
            None => EnvironmentLookup::Denied,
        };
        let option_kind = self.payload_kind(out, 0)?;
        match lookup {
            EnvironmentLookup::Found(EnvironmentValue::Absent) => {
                let absent = self.new_variant(option_kind, 1, 0, NO_PAYLOAD)?;
                self.tagged(out, 0, absent)
            }
            EnvironmentLookup::Found(EnvironmentValue::Present(text)) => {
                // The value is copied into the managed heap: charge it first.
                self.revised_charge(0, 128 + text.len() * 2)?;
                let string = self.allocate_string(text)?;
                let present = self.tagged(option_kind, 0, string)?;
                self.tagged(out, 0, present)
            }
            EnvironmentLookup::Found(EnvironmentValue::InvalidEncoding) => {
                self.environment_issue(out, INVALID_ENCODING)
            }
            EnvironmentLookup::Denied => self.environment_issue(out, DENIED),
            EnvironmentLookup::InvalidName => self.environment_issue(out, INVALID_NAME),
        }
    }
}

impl Runtime {
    /// `narrow environment(to:from:)`: the grant first, then the names' syntax, then their
    /// selection, in the order `environment value` checks them.
    fn narrow_environment(&mut self, args: &[(u64, u32)], out: u32) -> Result<u64, RuntimeError> {
        let ((list, list_kind), (grant, grant_kind)) = (args[0], args[1]);
        let Some(grant) = self.environment_grant(grant, grant_kind) else {
            return self.environment_issue(out, DENIED);
        };
        let mut names = Vec::new();
        for value in self.list_values(list, list_kind)? {
            names.push(self.get_string(value)?.to_owned());
        }
        match self.host.narrow_environment(grant, &names) {
            Ok(narrowed) => {
                let value = self.narrowed_value(self.payload_kind(out, 0)?, narrowed, 0)?;
                self.tagged(out, 0, value)
            }
            Err(rava_host::NarrowingIssue::Denied) => self.environment_issue(out, DENIED),
            Err(rava_host::NarrowingIssue::InvalidName) => {
                self.environment_issue(out, INVALID_NAME)
            }
            Err(rava_host::NarrowingIssue::Limit { resource, limit }) => Err(RuntimeError::budget(
                resource,
                limit as u64,
                Some(limit as u64 + 1),
            )),
        }
    }
}
