//! `Rava.Environment`'s lookup (Design 54, section 3; Design 112, WP06): an
//! EnvironmentGrant is a role-39 carrier whose `_storage` indexes the
//! runtime's launch grants; the host holds the captured snapshot.
use super::*;
use num_traits::ToPrimitive;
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
        let index = self.ri(value, kind).ok()?.to_usize()?;
        self.grants.get(index).copied()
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
        let ((name, _), (grant, grant_kind)) = (args[0], args[1]);
        self.tick()?;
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
