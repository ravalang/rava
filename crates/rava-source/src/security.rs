//! The entropy, secret and secret-export request grammar of Design 64
//! section 3 (Design 112, WP07 increment 7), shared by the core, the host and
//! launchers.

/// The four purposes a secret slot or create record may name.
pub const PURPOSES: &[&str] = &[
    "secret",
    "encryption-key",
    "authentication-key",
    "signing-key",
];

/// The uses each purpose admits, closed by purpose.
pub fn uses(purpose: &str) -> Option<&'static [&'static str]> {
    Some(match purpose {
        "secret" => &["password-record", "verify-password", "export"],
        "encryption-key" => &["seal", "open", "export"],
        "authentication-key" => &["authenticate", "verify-authenticator", "export"],
        "signing-key" => &["sign", "verification-key", "export"],
        _ => return None,
    })
}

/// Slot names and grant references are `[A-Za-z_][A-Za-z0-9_]{0,127}`.
pub fn valid_identifier(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 128
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

/// At most this many slots in one secret request.
pub const MAX_SLOTS_PER_REQUEST: usize = 64;
/// At most this many slots across a launch.
pub const MAX_SLOTS_PER_LAUNCH: usize = 256;
/// At most this many live secret and key handles in a launch.
pub const MAX_LIVE_HANDLES: u64 = 256;
/// At most this many bytes of retained secret storage in a launch.
pub const MAX_LIVE_BYTES: u64 = 16 * 1024 * 1024;
/// At most this many concurrent security calls in a launch.
pub const MAX_IN_FLIGHT: u64 = 64;
/// At most this many concurrent password calls in a launch.
pub const MAX_PASSWORD_CALLS: u64 = 2;
/// The most native scratch, in bytes, that concurrent security calls of a
/// launch hold together.
pub const MAX_NATIVE_SCRATCH: u64 = 256 * 1024 * 1024;
/// The raw environment bytes one slot may read.
pub const MAX_SLOT_ENVIRONMENT_BYTES: usize = 131_072;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_and_uses_follow_the_request_grammar() {
        for name in ["a", "_", "signing_key", "K1", &"n".repeat(128)] {
            assert!(valid_identifier(name), "{name}");
        }
        for name in ["", "1a", "a-b", "a b", "\u{e9}", &"n".repeat(129)] {
            assert!(!valid_identifier(name), "{name}");
        }
        for purpose in PURPOSES {
            assert!(uses(purpose).unwrap().contains(&"export"), "{purpose}");
        }
        assert_eq!(uses("signing-key").unwrap()[0], "sign");
        assert!(uses("key").is_none());
    }
}
