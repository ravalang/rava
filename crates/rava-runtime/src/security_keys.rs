//! `Rava.Security`'s authority operations on both engines (Design 64
//! sections 2, 3 and 5; Design 112, WP07 increment 7). The grants are
//! carriers whose `_storage` indexes the runtime's launch grants; secrets and
//! keys are closed types holding a handle into the runtime's resource handle
//! table. The host checks every grant and token, reserves quota, draws
//! entropy and does the cryptography; the runtime builds and reads values.
use super::*;
use num_traits::ToPrimitive;
use rava_host::Grant;
use rava_host::extensions::ResourceRef;
use rava_host::security::{EntropyIssue, Purpose, SecretIssue, SecurityFault, SecurityIssue};

/// The Argon2 workspace and its auxiliary scratch, which the runtime's
/// logical heap must be able to hold before any password work (Design 64
/// section 6).
const PASSWORD_SCRATCH: usize = 64 * 1024 * 1024 + 64 * 1024;

fn entropy_case(issue: EntropyIssue) -> usize {
    match issue {
        EntropyIssue::Denied => 0,
        EntropyIssue::TooLarge => 1,
        EntropyIssue::QuotaExceeded => 2,
        EntropyIssue::Unavailable => 3,
        EntropyIssue::Cancelled => 4,
    }
}

fn secret_case(issue: SecretIssue) -> usize {
    match issue {
        SecretIssue::Denied => 0,
        SecretIssue::Missing => 1,
        SecretIssue::InvalidMaterial => 2,
        SecretIssue::TooLarge => 3,
        SecretIssue::QuotaExceeded => 4,
        SecretIssue::Busy => 5,
        SecretIssue::Cancelled => 6,
    }
}

/// A forged, destroyed or another task's handle, or storage the host could
/// not reserve, is an execution fault.
fn fault(fault: SecurityFault) -> RuntimeError {
    match fault {
        SecurityFault::Handle(_) => RuntimeError::InvalidHandle,
        SecurityFault::Exhausted => RuntimeError::allocation("security storage", None),
    }
}

/// The purpose of each acquisition, keyed use and destroy code.
fn purpose(code: u32) -> Purpose {
    match code {
        176 | 177 | 190 | 191 | 192 | 196 => Purpose::Secret,
        178 | 181 | 188 | 189 | 193 | 197 => Purpose::EncryptionKey,
        179 | 182 | 185 | 186 | 194 | 198 => Purpose::AuthenticationKey,
        _ => Purpose::SigningKey,
    }
}

impl Runtime {
    /// The launch grant a Security grant carrier names, if in range; the
    /// host checks liveness, kind and generation.
    fn security_grant(&self, value: u64, kind: u32) -> Option<Grant> {
        let index = self.ri(value, kind).ok()?.to_usize()?;
        self.grants.get(index).copied()
    }

    /// The token a Secret or key value names in this runtime.
    fn key_token(&self, value: u64, kind: u32) -> Result<(u64, ResourceRef), RuntimeError> {
        self.io_resource(value, kind)
    }

    fn entropy_value(&mut self, kind: u32, issue: EntropyIssue) -> Result<u64, RuntimeError> {
        self.new_variant(kind, entropy_case(issue), 0, NO_PAYLOAD)
    }

    fn secret_value(&mut self, kind: u32, issue: SecretIssue) -> Result<u64, RuntimeError> {
        self.new_variant(kind, secret_case(issue), 0, NO_PAYLOAD)
    }

    /// A SecurityIssue value of `kind`, its causes typed.
    fn security_value_issue(
        &mut self,
        kind: u32,
        issue: SecurityIssue,
    ) -> Result<u64, RuntimeError> {
        match issue {
            SecurityIssue::Malformed => self.new_variant(kind, 0, 0, NO_PAYLOAD),
            SecurityIssue::UnsupportedProfile => self.new_variant(kind, 1, 0, NO_PAYLOAD),
            SecurityIssue::TooLarge => self.new_variant(kind, 2, 0, NO_PAYLOAD),
            SecurityIssue::AuthenticationFailed => self.new_variant(kind, 3, 0, NO_PAYLOAD),
            SecurityIssue::SecretFailure(cause) => {
                let cause_kind = self.payload_kind(kind, 4)?;
                let cause = self.secret_value(cause_kind, cause)?;
                self.tagged(kind, 4, cause)
            }
            SecurityIssue::EntropyFailure(cause) => {
                let cause_kind = self.payload_kind(kind, 5)?;
                let cause = self.entropy_value(cause_kind, cause)?;
                self.tagged(kind, 5, cause)
            }
            SecurityIssue::Cancelled => self.new_variant(kind, 6, 0, NO_PAYLOAD),
        }
    }

    fn entropy_failed(&mut self, out: u32, issue: EntropyIssue) -> Result<u64, RuntimeError> {
        let kind = self.payload_kind(out, 1)?;
        let issue = self.entropy_value(kind, issue)?;
        self.tagged(out, 1, issue)
    }

    fn secret_failed(&mut self, out: u32, issue: SecretIssue) -> Result<u64, RuntimeError> {
        let kind = self.payload_kind(out, 1)?;
        let issue = self.secret_value(kind, issue)?;
        self.tagged(out, 1, issue)
    }

    fn security_failed(&mut self, out: u32, issue: SecurityIssue) -> Result<u64, RuntimeError> {
        let kind = self.payload_kind(out, 1)?;
        let issue = self.security_value_issue(kind, issue)?;
        self.tagged(out, 1, issue)
    }

    /// `perfect` with a new Secret or key value of `out`'s success type.
    fn key_published(&mut self, out: u32, token: ResourceRef) -> Result<u64, RuntimeError> {
        let kind = self.payload_kind(out, 0)?;
        let value = self.io_value(kind, token)?;
        self.tagged(out, 0, value)
    }

    /// `perfect` with new Bytes.
    fn bytes_published(&mut self, out: u32, bytes: &[u8]) -> Result<u64, RuntimeError> {
        let kind = self.payload_kind(out, 0)?;
        let value = self.wrapped_bytes(kind, bytes)?;
        self.tagged(out, 0, value)
    }

    /// Fault before any password work if the logical heap cannot hold the
    /// Argon2 workspace on top of what is live.
    fn password_capacity(&self) -> Result<(), RuntimeError> {
        self.revised_charge(0, PASSWORD_SCRATCH).map(|_| ())
    }

    pub(super) fn security_authority(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let task = self.resource_task;
        let cancellation = self.task_cancellation();
        match code {
            // secure bytes, new identifier
            174 | 175 => {
                let (grant, count) = if code == 174 {
                    let [(count, count_kind), (grant, grant_kind)] =
                        args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                    (
                        self.security_grant(grant, grant_kind),
                        self.ri(count, count_kind)?.to_usize(),
                    )
                } else {
                    let [(grant, grant_kind)] =
                        args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                    (self.security_grant(grant, grant_kind), Some(16))
                };
                let Some(grant) = grant else {
                    return self.entropy_failed(out, EntropyIssue::Denied);
                };
                self.security_work(count.unwrap_or(0))?;
                match self
                    .host
                    .secure_bytes(grant, count, &cancellation)
                    .map_err(fault)?
                {
                    Ok(bytes) if code == 174 => self.bytes_published(out, &bytes),
                    Ok(bytes) => self.security_value(out, &bytes),
                    Err(issue) => self.entropy_failed(out, issue),
                }
            }
            // protect bytes, open secret and the key opens
            176..=180 => {
                let [(value, value_kind), (grant, grant_kind)] =
                    args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let Some(grant) = self.security_grant(grant, grant_kind) else {
                    return self.secret_failed(out, SecretIssue::Denied);
                };
                let result = if code == 176 {
                    let bytes = self.byte_data(value, value_kind)?;
                    self.security_work(bytes.len())?;
                    self.host.protect_bytes(task, grant, &bytes, &cancellation)
                } else {
                    let name = self.get_string(value)?.to_owned();
                    self.host
                        .open_slot(task, grant, &name, purpose(code), &cancellation)
                }
                .map_err(fault)?;
                match result {
                    Ok(token) => self.key_published(out, token),
                    Err(issue) => self.secret_failed(out, issue),
                }
            }
            // new encryption, authentication and signing keys
            181..=183 => {
                let [(secrets, secrets_kind), (entropy, entropy_kind)] =
                    args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let Some(secrets) = self.security_grant(secrets, secrets_kind) else {
                    return self
                        .security_failed(out, SecurityIssue::SecretFailure(SecretIssue::Denied));
                };
                let Some(entropy) = self.security_grant(entropy, entropy_kind) else {
                    return self
                        .security_failed(out, SecurityIssue::EntropyFailure(EntropyIssue::Denied));
                };
                match self
                    .host
                    .new_key(task, secrets, entropy, purpose(code), &cancellation)
                    .map_err(fault)?
                {
                    Ok(token) => self.key_published(out, token),
                    Err(issue) => self.security_failed(out, issue),
                }
            }
            // verification key(for:)
            184 => {
                let [(key, key_kind)] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let (_, token) = self.key_token(key, key_kind)?;
                match self
                    .host
                    .verification_key_for(task, token, &cancellation)
                    .map_err(fault)?
                {
                    Ok(public) => self.security_value(out, &public),
                    Err(issue) => self.security_failed(out, issue),
                }
            }
            // authenticate bytes, sign bytes
            185 | 187 => {
                let [
                    (content, content_kind),
                    (context, context_kind),
                    (key, key_kind),
                ] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let content = self.byte_data(content, content_kind)?;
                let context = self.byte_data(context, context_kind)?;
                let (_, token) = self.key_token(key, key_kind)?;
                self.security_work(content.len().saturating_add(context.len()))?;
                let result = if code == 185 {
                    self.host
                        .authenticate_bytes(task, token, &content, &context, &cancellation)
                        .map(|result| result.map(|tag| tag.to_vec()))
                } else {
                    self.host
                        .sign_bytes(task, token, &content, &context, &cancellation)
                        .map(|result| result.map(|signature| signature.to_vec()))
                }
                .map_err(fault)?;
                match result {
                    Ok(bytes) => self.security_value(out, &bytes),
                    Err(issue) => self.security_failed(out, issue),
                }
            }
            // verify authenticator
            186 => {
                let [
                    (tag, tag_kind),
                    (content, content_kind),
                    (context, context_kind),
                    (key, key_kind),
                ] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let tag = self.carrier_bytes(tag, tag_kind)?;
                let content = self.byte_data(content, content_kind)?;
                let context = self.byte_data(context, context_kind)?;
                let (_, token) = self.key_token(key, key_kind)?;
                self.security_work(content.len().saturating_add(context.len()))?;
                match self
                    .host
                    .verify_authenticator(task, token, &tag, &content, &context, &cancellation)
                    .map_err(fault)?
                {
                    Ok(valid) => self.tagged(out, 0, u64::from(valid)),
                    Err(issue) => self.security_failed(out, issue),
                }
            }
            // seal bytes
            188 => {
                let [
                    (content, content_kind),
                    (context, context_kind),
                    (key, key_kind),
                    (entropy, entropy_kind),
                ] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let content = self.byte_data(content, content_kind)?;
                let context = self.byte_data(context, context_kind)?;
                let (_, token) = self.key_token(key, key_kind)?;
                self.security_work(content.len().saturating_add(context.len()))?;
                let Some(entropy) = self.security_grant(entropy, entropy_kind) else {
                    return self
                        .security_failed(out, SecurityIssue::EntropyFailure(EntropyIssue::Denied));
                };
                match self
                    .host
                    .seal_bytes(task, token, entropy, &content, &context, &cancellation)
                    .map_err(fault)?
                {
                    Ok(envelope) => self.security_value(out, &envelope),
                    Err(issue) => self.security_failed(out, issue),
                }
            }
            // open bytes
            189 => {
                let [
                    (sealed, sealed_kind),
                    (context, context_kind),
                    (key, key_kind),
                ] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let envelope = self.carrier_bytes(sealed, sealed_kind)?;
                let context = self.byte_data(context, context_kind)?;
                let (_, token) = self.key_token(key, key_kind)?;
                self.security_work(envelope.len().saturating_add(context.len()))?;
                match self
                    .host
                    .open_bytes(task, token, &envelope, &context, &cancellation)
                    .map_err(fault)?
                {
                    Ok(plaintext) => self.bytes_published(out, &plaintext),
                    Err(issue) => self.security_failed(out, issue),
                }
            }
            // password record
            190 => {
                let [(secret, secret_kind), (entropy, entropy_kind)] =
                    args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let (_, token) = self.key_token(secret, secret_kind)?;
                self.password_capacity()?;
                self.security_work(PASSWORD_SCRATCH)?;
                let Some(entropy) = self.security_grant(entropy, entropy_kind) else {
                    return self
                        .security_failed(out, SecurityIssue::EntropyFailure(EntropyIssue::Denied));
                };
                match self
                    .host
                    .password_record(task, token, entropy, &cancellation)
                    .map_err(fault)?
                {
                    Ok(record) => self.security_value(out, &record),
                    Err(issue) => self.security_failed(out, issue),
                }
            }
            // verify password
            191 => {
                let [(secret, secret_kind), (record, record_kind)] =
                    args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let (_, token) = self.key_token(secret, secret_kind)?;
                let record = self.carrier_bytes(record, record_kind)?;
                self.password_capacity()?;
                self.security_work(PASSWORD_SCRATCH)?;
                match self
                    .host
                    .verify_password(task, token, &record, &cancellation)
                    .map_err(fault)?
                {
                    Ok(valid) => self.tagged(out, 0, u64::from(valid)),
                    Err(issue) => self.security_failed(out, issue),
                }
            }
            // export secret and the key exports
            192..=195 => {
                let [(value, value_kind), (grant, grant_kind)] =
                    args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let (_, token) = self.key_token(value, value_kind)?;
                let Some(grant) = self.security_grant(grant, grant_kind) else {
                    return self.secret_failed(out, SecretIssue::Denied);
                };
                match self
                    .host
                    .export_material(task, token, purpose(code), grant, &cancellation)
                    .map_err(fault)?
                {
                    Ok(bytes) => self.bytes_published(out, &bytes),
                    Err(issue) => self.secret_failed(out, issue),
                }
            }
            // destroy secret and the key destroys: consume, wipe, release
            196..=199 => {
                let [(value, value_kind)] =
                    args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let (handle, token) = self.key_token(value, value_kind)?;
                self.host
                    .destroy_material(task, token, purpose(code))
                    .map_err(fault)?;
                self.io_handles.remove(&handle);
                Ok(0)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}
