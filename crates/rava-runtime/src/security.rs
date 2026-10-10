//! `Rava.Security` on both engines (Design 64 sections 1, 2 and 4; Design
//! 112, WP07 increments 6 and 7). The seven encoded values are carriers
//! holding their exact bytes; the host admits the bytes and does every
//! cryptographic computation, and the runtime only builds and reads values.
use super::*;
use rava_host::security::{self as host, ValueIssue};

/// SecurityIssue cases, in declaration order.
const MALFORMED: usize = 0;
const UNSUPPORTED_PROFILE: usize = 1;
const TOO_LARGE: usize = 2;

impl Runtime {
    pub(super) fn security_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::security::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
        self.tick()?;
        match code {
            // Constructors from bytes: admit, then publish a copy.
            158 | 159 | 161 | 163 | 166 | 168 | 170 | 173 => {
                let [(bytes, kind)] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let bytes = self.byte_data(bytes, kind)?;
                self.security_work(bytes.len())?;
                let admitted = match code {
                    158 => host::digest(&bytes).map(|digest| digest.to_vec()),
                    159 | 166 => host::exact::<32>(&bytes).map(|_| bytes),
                    161 => host::verification_key(&bytes).map(|_| bytes),
                    163 => host::exact::<64>(&bytes).map(|_| bytes),
                    168 => host::sealed_bytes(&bytes).map(|()| bytes),
                    170 => host::password_record(&bytes).map(|()| bytes),
                    _ => host::exact::<16>(&bytes).map(|_| bytes),
                };
                match admitted {
                    Ok(bytes) => self.security_value(out, &bytes),
                    Err(issue) => self.security_issue(out, issue),
                }
            }
            // Accessors: the exact bytes, as a new Bytes value.
            160 | 162 | 164 | 167 | 169 | 171 | 172 => {
                let [(value, kind)] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let bytes = self.carrier_bytes(value, kind)?;
                self.security_work(bytes.len())?;
                self.wrapped_bytes(out, &bytes)
            }
            165 => {
                let [
                    (signature, signature_kind),
                    (content, content_kind),
                    (context, context_kind),
                    (key, key_kind),
                ] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let signature: [u8; 64] =
                    host::exact(&self.carrier_bytes(signature, signature_kind)?)
                        .map_err(|_| RuntimeError::InvalidKind)?;
                let key: [u8; 32] = host::exact(&self.carrier_bytes(key, key_kind)?)
                    .map_err(|_| RuntimeError::InvalidKind)?;
                let content = self.byte_data(content, content_kind)?;
                let context = self.byte_data(context, context_kind)?;
                self.security_work(content.len().saturating_add(context.len()))?;
                match host::verify_signature(&signature, &content, &context, &key) {
                    Ok(valid) => self.tagged(out, 0, u64::from(valid)),
                    Err(issue) => self.security_issue(out, issue),
                }
            }
            174..=199 => self.security_authority(code, args, out),
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    /// One work step for each started 64 KiB of input, before the work.
    pub(super) fn security_work(&mut self, bytes: usize) -> Result<(), RuntimeError> {
        for _ in 0..bytes.div_ceil(64 * 1024) {
            self.tick()?;
        }
        Ok(())
    }

    /// The bytes a Security carrier holds.
    pub(super) fn carrier_bytes(&mut self, value: u64, kind: u32) -> Result<Vec<u8>, RuntimeError> {
        let field = self.rf(value, kind, 0)?;
        let field_kind = self.field_kind(kind, 0)?;
        self.byte_data(field, field_kind)
    }

    /// `perfect` with a new carrier of `out`'s success type holding `bytes`.
    pub(super) fn security_value(&mut self, out: u32, bytes: &[u8]) -> Result<u64, RuntimeError> {
        let carrier_kind = self.payload_kind(out, 0)?;
        let bytes_kind = self.field_kind(carrier_kind, 0)?;
        let value = self.wrapped_bytes(bytes_kind, bytes)?;
        let carrier = self.build_record(carrier_kind, &[value])?;
        self.tagged(out, 0, carrier)
    }

    /// `imperfect` with the SecurityIssue case of `issue`; an allocation
    /// failure is an execution fault.
    fn security_issue(&mut self, out: u32, issue: ValueIssue) -> Result<u64, RuntimeError> {
        let case = match issue {
            ValueIssue::Malformed => MALFORMED,
            ValueIssue::UnsupportedProfile => UNSUPPORTED_PROFILE,
            ValueIssue::TooLarge => TOO_LARGE,
            ValueIssue::Exhausted => {
                return Err(RuntimeError::allocation("security framing", None));
            }
        };
        let issue_kind = self.payload_kind(out, 1)?;
        let issue = self.new_variant(issue_kind, case, 0, NO_PAYLOAD)?;
        self.tagged(out, 1, issue)
    }
}
