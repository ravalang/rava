//! The selected-environment grant's request grammar (Design 54, CONTRACTS
//! "Selected environment"), shared by the core, the host and launchers.

/// Names are `[A-Za-z_][A-Za-z0-9_]*`, at most this many bytes.
pub const MAX_NAME_BYTES: usize = 128;
/// A grant selects 1 to this many names.
pub const MAX_NAMES: usize = 256;
/// The largest `maximum_bytes` a grant may request.
pub const MAX_GRANT_BYTES: usize = 1_048_576;

/// Whether `name` is a valid environment variable name for a grant.
pub fn valid_name(name: &[u8]) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && (name[0].is_ascii_alphabetic() || name[0] == b'_')
        && name
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

#[cfg(test)]
mod tests {
    use super::valid_name;

    #[test]
    fn names_follow_the_grant_grammar() {
        for name in ["A", "_", "APP_MODE", "a1", &"N".repeat(128)] {
            assert!(valid_name(name.as_bytes()), "{name}");
        }
        for name in ["", "1A", "A-B", "A B", "\u{e9}", &"N".repeat(129)] {
            assert!(!valid_name(name.as_bytes()), "{name}");
        }
    }
}
