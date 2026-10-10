//! Rava.Random's reproducible generator (Design 64 section 2; Design 112,
//! implementation notes). A Generator is a role-38 record of its 32-byte seed
//! and a byte position in `0..=2^38`; its stream is RFC 8439 ChaCha20 keyed by
//! the seed, with an all-zero nonce and block counter zero at position zero.
use super::*;
use chacha20::{
    ChaCha20, ChaChaCore, R20,
    cipher::{KeyIvInit, StreamCipher, StreamCipherCore, StreamCipherSeek},
    variants::Ietf,
};
use num_traits::ToPrimitive;
use rava_core::random::{END_POSITION, MAX_GENERATED_BYTES, SEED_BYTES};

/// RandomIssue cases, in declaration order.
const INVALID_SEED: usize = 0;
const TOO_LARGE: usize = 1;
const EXHAUSTED: usize = 2;

/// Where the stream's last block, block counter `2^32 - 1`, begins.
const LAST_BLOCK: u64 = END_POSITION - 64;

/// Bytes `[position, position + count)` of the stream keyed by `seed`.
/// Callers keep `position + count <= 2^38`, the end of ChaCha20's counter.
pub(crate) fn keystream(seed: &[u8; SEED_BYTES], position: u64, count: usize) -> Vec<u8> {
    let end = position + count as u64;
    let mut bytes = vec![0u8; count];
    let checked = end.min(LAST_BLOCK);
    if position < checked {
        let mut cipher = ChaCha20::new(&(*seed).into(), &[0u8; 12].into());
        cipher.seek(position);
        cipher.apply_keystream(&mut bytes[..(checked - position) as usize]);
    }
    if end > LAST_BLOCK {
        let block = last_block(seed);
        let from = position.max(LAST_BLOCK);
        bytes[(from - position) as usize..]
            .copy_from_slice(&block[(from - LAST_BLOCK) as usize..(end - LAST_BLOCK) as usize]);
    }
    bytes
}

/// The stream's last block. RFC 8439 defines block counter `2^32 - 1`, but
/// the checked stream wrapper counts it as beyond the end, so this block is
/// written through the cipher's core, which is discarded afterwards.
fn last_block(seed: &[u8; SEED_BYTES]) -> [u8; 64] {
    let mut core = ChaChaCore::<R20, Ietf>::new(&(*seed).into(), &[0u8; 12].into());
    core.set_block_pos(u32::MAX);
    let mut block = Default::default();
    core.write_keystream_block(&mut block);
    let mut bytes = [0u8; 64];
    bytes.copy_from_slice(&block);
    bytes
}

/// The issue a request for `count` bytes at `position` meets, if any:
/// `TooLarge` first (a count that does not fit is `None`), then `Exhausted`.
fn refusal(position: u64, count: Option<u64>) -> Option<usize> {
    match count {
        None => Some(TOO_LARGE),
        Some(count) if count > MAX_GENERATED_BYTES => Some(TOO_LARGE),
        Some(count) if position + count > END_POSITION => Some(EXHAUSTED),
        Some(_) => None,
    }
}

impl Runtime {
    fn random_issue(&mut self, out: u32, case: usize) -> Result<u64, RuntimeError> {
        let issue_kind = self.payload_kind(out, 1)?;
        let issue = self.new_variant(issue_kind, case, 0, NO_PAYLOAD)?;
        self.tagged(out, 1, issue)
    }

    /// A Nat argument as a u64, or None when it is larger.
    fn small_natural(&self, value: u64, kind: u32) -> Result<Option<u64>, RuntimeError> {
        let integer = self.rf(value, kind, 0)?;
        Ok(self.get(integer)?.to_u64())
    }

    pub(super) fn random_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::random::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
        let generator_kind = match code {
            140 => self.payload_kind(out, 0)?,
            _ => args[1].1,
        };
        match code {
            140 => {
                let (seed, _) = args[0];
                let length = self
                    .byte_buffers
                    .get(&seed)
                    .ok_or(RuntimeError::InvalidHandle)?
                    .len();
                if length != SEED_BYTES {
                    return self.random_issue(out, INVALID_SEED);
                }
                let position = self.natural(self.field_kind(generator_kind, 1)?, 0)?;
                let generator = self.build_record(generator_kind, &[seed, position])?;
                self.tagged(out, 0, generator)
            }
            141 => {
                let ((count, count_kind), (generator, _)) = (args[0], args[1]);
                let count = self.small_natural(count, count_kind)?;
                let seed = self.rf(generator, generator_kind, 0)?;
                let position_handle = self.rf(generator, generator_kind, 1)?;
                let position = self
                    .small_natural(position_handle, self.field_kind(generator_kind, 1)?)?
                    .filter(|position| *position <= END_POSITION)
                    .ok_or(RuntimeError::InvalidKind)?;
                if let Some(issue) = refusal(position, count) {
                    return self.random_issue(out, issue);
                }
                let count = count.expect("a refused count returned above");
                let generated_kind = self.payload_kind(out, 0)?;
                let bytes_kind = self.field_kind(generated_kind, 0)?;
                if count == 0 {
                    let empty = self.wrapped_bytes(bytes_kind, &[])?;
                    let result = self.build_record(generated_kind, &[empty, generator])?;
                    return self.tagged(out, 0, result);
                }
                // One work step per started 64-byte block, and the heap must
                // hold the result before the keystream is written.
                let blocks = (position + count).div_ceil(64) - position / 64;
                for _ in 0..blocks {
                    self.tick()?;
                }
                self.revised_charge(0, count as usize + 208)?;
                let key: [u8; SEED_BYTES] = self
                    .byte_buffers
                    .get(&seed)
                    .ok_or(RuntimeError::InvalidHandle)?
                    .as_ref()
                    .try_into()
                    .map_err(|_| RuntimeError::InvalidKind)?;
                let stream = keystream(&key, position, count as usize);
                let value = self.wrapped_bytes(bytes_kind, &stream)?;
                let next_position = self.natural(
                    self.field_kind(generator_kind, 1)?,
                    (position + count) as usize,
                )?;
                let next = self.build_record(generator_kind, &[seed, next_position])?;
                let result = self.build_record(generated_kind, &[value, next])?;
                self.tagged(out, 0, result)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8439 Appendix A.1 block vectors with an all-zero nonce, also
    /// computed by an independent implementation of the block function.
    const VECTORS: [(&[u8; 32], u64, &str); 4] = [
        (
            &[0; 32],
            0,
            "76b8e0ada0f13d90405d6ae55386bd28bdd219b8a08ded1aa836efcc8b770dc7da41597c5157488d7724e03fb8d84a376a43b8f41518a11cc387b669b2ee6586",
        ),
        (
            &[0; 32],
            1,
            "9f07e7be5551387a98ba977c732d080dcb0f29a048e3656912c6533e32ee7aed29b721769ce64e43d57133b074d839d531ed1f28510afb45ace10a1f4b794d6f",
        ),
        (
            &[
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 1,
            ],
            1,
            "3aeb5224ecf849929b9d828db1ced4dd832025e8018b8160b82284f3c949aa5a8eca00bbb4a73bdad192b5c42f73f2fd4e273644c8b36125a64addeb006c13a0",
        ),
        (
            &[
                0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0,
            ],
            2,
            "72d54dfbf12ec44b362692df94137f328fea8da73990265ec1bbbea1ae9af0ca13b25aa26cb4a648cb9b9d1be65b2c0924a66c54d545ec1b7374f4872e99f096",
        ),
    ];

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn the_stream_is_rfc_8439_chacha20_with_a_zero_nonce() {
        for (key, block, expected) in VECTORS {
            assert_eq!(hex(&keystream(key, block * 64, 64)), expected);
        }
        // Byte p of the stream is byte p mod 64 of block p div 64, across
        // block boundaries and in any split.
        let whole = keystream(&[0; 32], 0, 128);
        assert_eq!(hex(&whole[..64]), VECTORS[0].2);
        assert_eq!(hex(&whole[64..]), VECTORS[1].2);
        assert_eq!(keystream(&[0; 32], 63, 2), &whole[63..65]);
        assert_eq!(keystream(&[0; 32], 1, 0), Vec::<u8>::new());
    }

    #[test]
    fn too_large_comes_before_exhausted_and_both_admit_their_maximum() {
        let max = MAX_GENERATED_BYTES;
        assert_eq!(refusal(0, Some(max)), None);
        assert_eq!(refusal(0, Some(max + 1)), Some(TOO_LARGE));
        assert_eq!(refusal(0, None), Some(TOO_LARGE));
        assert_eq!(refusal(END_POSITION - 1, Some(1)), None);
        assert_eq!(refusal(END_POSITION - 1, Some(2)), Some(EXHAUSTED));
        assert_eq!(refusal(END_POSITION, Some(0)), None);
        assert_eq!(refusal(END_POSITION, Some(1)), Some(EXHAUSTED));
        assert_eq!(refusal(END_POSITION, Some(max + 1)), Some(TOO_LARGE));
        assert_eq!(refusal(END_POSITION - max, Some(max)), None);
    }

    /// Blocks `2^32 - 2` and `2^32 - 1` for the key of 32 bytes 7 and a zero
    /// nonce, computed by the independent implementation of the block function.
    const BEFORE_LAST: &str = "2d6e7a9530d080e2a0ac8b7feae879b617f4ee3614a5e68ce8572789af52bbc687758c4f9c49ed01518df6217136674da806b7a7c8e2cfb9970a7ce0c46b3715";
    const LAST: &str = "90769cdc0b165851ed7ca999897befd3e080930956656ec891349672067fe090fbde5435e147d13f2936a0d09e7a8fdf0cd870b8a969289cc96fc39dba0652a3";

    #[test]
    fn the_final_blocks_and_the_final_byte_are_rfc_8439() {
        let seed = [7; 32];
        assert_eq!(hex(&keystream(&seed, END_POSITION - 64, 64)), LAST);
        assert_eq!(hex(&keystream(&seed, END_POSITION - 128, 64)), BEFORE_LAST);
        // A slice across the last boundary joins the checked stream and the
        // last block; the final byte is the last block's byte 63.
        assert_eq!(
            hex(&keystream(&seed, END_POSITION - 96, 64)),
            format!("{}{}", &BEFORE_LAST[64..], &LAST[..64])
        );
        assert_eq!(hex(&keystream(&seed, END_POSITION - 1, 1)), &LAST[126..]);
        assert_eq!(keystream(&seed, END_POSITION, 0), Vec::<u8>::new());
    }
}
