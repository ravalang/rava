//! SHA-256 of large native inputs through the CPU's SHA instructions.
//! `sha2` 0.10 hashes in software on Apple silicon,
//! about eight times slower; the digests are the same.

/// An incremental SHA-256 computation.
pub struct Sha256(ring::digest::Context);

impl Sha256 {
    pub fn new() -> Self {
        Self(ring::digest::Context::new(&ring::digest::SHA256))
    }
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }
    /// The 32-byte digest.
    pub fn finish(self) -> [u8; 32] {
        let mut bytes = [0u8; 32];
        bytes.copy_from_slice(self.0.finish().as_ref());
        bytes
    }
    /// The digest as 64 lower-case hexadecimal digits.
    pub fn finish_hex(self) -> String {
        self.finish()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::Sha256;
    use sha2::Digest as _;

    #[test]
    fn digests_equal_the_software_implementation() {
        let large: Vec<u8> = (0..3 * 1024 * 1024 + 7)
            .map(|i| (i * 31 % 251) as u8)
            .collect();
        for input in [
            &b""[..],
            b"a",
            &[7u8; 63],
            &[7u8; 64],
            &[7u8; 65],
            &[7u8; 128],
            &large,
        ] {
            let mut hasher = Sha256::new();
            // Split updates must not change the result.
            let (first, second) = input.split_at(input.len() / 3);
            hasher.update(first);
            hasher.update(second);
            assert_eq!(
                hasher.finish(),
                <[u8; 32]>::from(sha2::Sha256::digest(input))
            );
        }
        let mut empty = Sha256::new();
        empty.update(b"");
        assert_eq!(
            empty.finish_hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
