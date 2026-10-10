//! `Rava.Security`'s values and checks (Design 64 sections 1, 2 and 4;
//! Design 112, WP07 increments 6 and 7).
//!
//! The pure functions here admit the encoded values (digest, public key,
//! signature, authenticator, sealed envelope, password record, identifier)
//! and verify signatures; they read no clock, environment or entropy.
//! Profiles are fixed: SHA-256 through ring, strict Ed25519 through
//! ed25519-dalek over a length-delimited frame, the `RVSB` and `RVPW` byte
//! grammars of section 4. `authority` holds the grants, the launch's secret
//! table and the keyed operations.

/// The largest message, in bytes, that hashing, signing and sealing accept.
pub const MESSAGE_MAX: usize = 16 * 1024 * 1024;
/// The largest context, in bytes.
pub const CONTEXT_MAX: usize = 1024;
/// The largest Secret, in bytes.
pub const SECRET_MAX: usize = 65_536;
/// The largest password a password record accepts, in bytes.
pub const PASSWORD_MAX: usize = 1024;
/// The most bytes one entropy call returns.
pub const ENTROPY_CALL_MAX: usize = 1_048_576;

/// The frame tag of `hmac-sha256-v1`.
pub const HMAC_TAG: u8 = 0x01;
/// The frame tag of `ed25519-strict-v1`.
pub const SIGNATURE_TAG: u8 = 0x02;

/// The sealed envelope's magic and version, `RVSB` 0x01.
pub const SEALED_MAGIC: &[u8; 4] = b"RVSB";
/// The password record's magic and version, `RVPW` 0x01.
pub const RECORD_MAGIC: &[u8; 4] = b"RVPW";
/// The only version either grammar admits.
pub const PROFILE_VERSION: u8 = 0x01;
/// Envelope bytes around the ciphertext: magic, version, nonce, length, tag.
pub const SEALED_OVERHEAD: usize = 4 + 1 + 24 + 8 + 16;
/// A password record's exact length: magic, version, salt, verifier.
pub const RECORD_LENGTH: usize = 4 + 1 + 16 + 32;

/// Why an encoded value or a pure check is refused, as `SecurityIssue`'s
/// first cases; `Exhausted` is an allocation failure, an execution fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueIssue {
    Malformed,
    UnsupportedProfile,
    TooLarge,
    Exhausted,
}

/// SHA-256 of exact content, including empty content.
pub fn digest(content: &[u8]) -> Result<[u8; 32], ValueIssue> {
    if content.len() > MESSAGE_MAX {
        return Err(ValueIssue::TooLarge);
    }
    let digest = ring::digest::digest(&ring::digest::SHA256, content);
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(digest.as_ref());
    Ok(bytes)
}

/// Exactly `N` bytes, or `Malformed`.
pub fn exact<const N: usize>(bytes: &[u8]) -> Result<[u8; N], ValueIssue> {
    bytes.try_into().map_err(|_| ValueIssue::Malformed)
}

/// An Ed25519 public key: exactly 32 bytes that decode to a point that is not
/// of small order (`is_weak`).
pub fn verification_key(bytes: &[u8]) -> Result<[u8; 32], ValueIssue> {
    let encoded = exact::<32>(bytes)?;
    let key =
        ed25519_dalek::VerifyingKey::from_bytes(&encoded).map_err(|_| ValueIssue::Malformed)?;
    if key.is_weak() {
        return Err(ValueIssue::Malformed);
    }
    Ok(encoded)
}

/// `frame(tag, context, content)` of section 4:
/// `RAVA-SECURITY 0x00 tag len(context):u32be context len(content):u64be content`.
pub fn frame(tag: u8, context: &[u8], content: &[u8]) -> Result<Vec<u8>, ValueIssue> {
    if content.len() > MESSAGE_MAX || context.len() > CONTEXT_MAX {
        return Err(ValueIssue::TooLarge);
    }
    let length = 13 + 1 + 1 + 4 + context.len() + 8 + content.len();
    let mut framed = Vec::new();
    framed
        .try_reserve_exact(length)
        .map_err(|_| ValueIssue::Exhausted)?;
    framed.extend_from_slice(b"RAVA-SECURITY");
    framed.push(0x00);
    framed.push(tag);
    framed.extend_from_slice(&(context.len() as u32).to_be_bytes());
    framed.extend_from_slice(context);
    framed.extend_from_slice(&(content.len() as u64).to_be_bytes());
    framed.extend_from_slice(content);
    Ok(framed)
}

/// Strict Ed25519 verification of the framed content: a valid but incorrect
/// or malleable signature is `false`; only the bounds are refusals.
pub fn verify_signature(
    signature: &[u8; 64],
    content: &[u8],
    context: &[u8],
    key: &[u8; 32],
) -> Result<bool, ValueIssue> {
    let framed = frame(SIGNATURE_TAG, context, content)?;
    // An admitted VerificationKey always decodes; a stale encoding is refused.
    let key = ed25519_dalek::VerifyingKey::from_bytes(key).map_err(|_| ValueIssue::Malformed)?;
    let signature = ed25519_dalek::Signature::from_bytes(signature);
    Ok(key.verify_strict(&framed, &signature).is_ok())
}

/// The sealed envelope's structure, without authenticating it:
/// `RVSB 0x01 nonce[24] length:u64be ciphertext[length] tag[16]`.
pub fn sealed_bytes(bytes: &[u8]) -> Result<(), ValueIssue> {
    if bytes.len() < 4 || &bytes[..4] != SEALED_MAGIC {
        return Err(ValueIssue::Malformed);
    }
    match bytes.get(4) {
        None => return Err(ValueIssue::Malformed),
        Some(&PROFILE_VERSION) => {}
        Some(_) => return Err(ValueIssue::UnsupportedProfile),
    }
    let length = bytes
        .get(29..37)
        .ok_or(ValueIssue::Malformed)?
        .try_into()
        .map(u64::from_be_bytes)
        .map_err(|_| ValueIssue::Malformed)?;
    if length > MESSAGE_MAX as u64 {
        return Err(ValueIssue::TooLarge);
    }
    if bytes.len() as u64 != SEALED_OVERHEAD as u64 + length {
        return Err(ValueIssue::Malformed);
    }
    Ok(())
}

/// The password record's structure: `RVPW 0x01 salt[16] verifier[32]`,
/// exactly 53 bytes.
pub fn password_record(bytes: &[u8]) -> Result<(), ValueIssue> {
    if bytes.len() < 4 || &bytes[..4] != RECORD_MAGIC {
        return Err(ValueIssue::Malformed);
    }
    match bytes.get(4) {
        None => return Err(ValueIssue::Malformed),
        Some(&PROFILE_VERSION) => {}
        Some(_) => return Err(ValueIssue::UnsupportedProfile),
    }
    if bytes.len() != RECORD_LENGTH {
        return Err(ValueIssue::Malformed);
    }
    Ok(())
}

mod authority;
pub(crate) use authority::{Authority, manifest_request};
pub use authority::{
    CreateRecord, Encoding, EntropyIssue, EntropyRequest, Keyed, Material, Purpose,
    SecretExportRequest, SecretIssue, SecretRequest, SecretSlot, SecurityFault, SecurityIssue,
    SecurityRequest, SlotValues,
};

#[cfg(test)]
mod tests;
