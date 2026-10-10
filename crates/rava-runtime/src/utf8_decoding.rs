//! `Rava.Bytes`'s UTF-8 decoding (Design 72 decision 8): lossy decoding of
//! a whole value and strict incremental
//! decoding of chunks, codes 233–234. Both follow Unicode 16 §3.9's maximal
//! subparts, the policy of `std::str::Utf8Chunks` in the pinned toolchain.
use super::*;
use std::ops::RangeInclusive;

/// The length of the well-formed sequence `lead` starts and the range of its
/// second byte, or `None` when `lead` starts none (Unicode 16, Table 3-7).
fn sequence(lead: u8) -> Option<(usize, RangeInclusive<u8>)> {
    match lead {
        0x00..=0x7f => Some((1, 0x80..=0xbf)),
        0xc2..=0xdf => Some((2, 0x80..=0xbf)),
        0xe0 => Some((3, 0xa0..=0xbf)),
        0xe1..=0xec | 0xee..=0xef => Some((3, 0x80..=0xbf)),
        0xed => Some((3, 0x80..=0x9f)),
        0xf0 => Some((4, 0x90..=0xbf)),
        0xf1..=0xf3 => Some((4, 0x80..=0xbf)),
        0xf4 => Some((4, 0x80..=0x8f)),
        _ => None,
    }
}

/// Whether `bytes` is empty or a proper prefix of a well-formed sequence:
/// the pending bytes a decoder may hold.
fn incomplete_prefix(bytes: &[u8]) -> bool {
    let Some(&lead) = bytes.first() else {
        return true;
    };
    let Some((length, second)) = sequence(lead) else {
        return false;
    };
    bytes.len() < length
        && bytes.iter().skip(1).enumerate().all(|(position, byte)| {
            if position == 0 {
                second.contains(byte)
            } else {
                (0x80..=0xbf).contains(byte)
            }
        })
}

/// The bytes of `decode utf8 lossy`'s result: every valid byte, and three
/// for each maximal invalid subpart's U+FFFD.
fn lossy_size(bytes: &[u8]) -> usize {
    bytes
        .utf8_chunks()
        .map(|piece| piece.valid().len() + if piece.invalid().is_empty() { 0 } else { 3 })
        .sum()
}

/// One chunk's decoding.
#[derive(Debug, PartialEq, Eq)]
enum Decoded {
    /// The text decoded from the pending bytes and the chunk, as a prefix
    /// length of their concatenation, and the next decoder's pending bytes.
    Text { decoded: usize, pending: Vec<u8> },
    /// A malformed subpart: the decoded prefix length, the byte index in the
    /// chunk of the first byte not consumed, and the chunk's and the
    /// decoder's bytes in the subpart.
    Malformed {
        decoded: usize,
        at: usize,
        invalid: usize,
        pending: usize,
    },
}

/// Decode `joined`, the decoder's `pending` bytes followed by the chunk.
/// `pending` has already been checked to be a valid incomplete prefix.
fn decode_chunk(joined: &[u8], pending: usize) -> Decoded {
    let mut position = 0;
    for piece in joined.utf8_chunks() {
        position += piece.valid().len();
        let invalid = piece.invalid();
        if invalid.is_empty() {
            continue;
        }
        let end = position + invalid.len();
        // An incomplete sequence at the very end waits for the next chunk.
        if end == joined.len() && incomplete_prefix(invalid) {
            return Decoded::Text {
                decoded: position,
                pending: invalid.to_vec(),
            };
        }
        return Decoded::Malformed {
            decoded: position,
            at: position.saturating_sub(pending),
            invalid: end.saturating_sub(position.max(pending)),
            pending: pending.min(end).saturating_sub(position),
        };
    }
    Decoded::Text {
        decoded: joined.len(),
        pending: Vec::new(),
    }
}

impl Runtime {
    pub(super) fn decoding_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let ceiling = self.budgets.string_bytes;
        match code {
            // decode utf8 lossy: every input byte yields at least one output
            // byte, so an input above the ceiling faults before any pass.
            233 => {
                let octets = self.octets(args[0].0)?;
                if octets.len() > ceiling {
                    return Err(RuntimeError::budget(
                        "String bytes",
                        ceiling as u64,
                        Some(octets.len() as u64),
                    ));
                }
                self.codec_work(octets.len())?;
                let size = lossy_size(&octets);
                if size > ceiling {
                    return Err(RuntimeError::budget(
                        "String bytes",
                        ceiling as u64,
                        Some(size as u64),
                    ));
                }
                self.codec_work(size)?;
                self.revised_charge(0, 128 + size * 2)?;
                let mut text = String::new();
                text.try_reserve_exact(size)
                    .map_err(|_| RuntimeError::allocation("String bytes", Some(size as u64)))?;
                for piece in octets.utf8_chunks() {
                    text.push_str(piece.valid());
                    if !piece.invalid().is_empty() {
                        text.push('\u{fffd}');
                    }
                }
                self.allocate_string(text)
            }
            // decode utf8 chunk
            234 => {
                let chunk = self.octets(args[0].0)?;
                let (decoder, decoder_kind) = args[1];
                let pending = self.octets(self.rf(decoder, decoder_kind, 0)?)?;
                // A hand-built decoder's pending bytes are checked first,
                // whatever the chunk's size.
                if pending.len() > 3 || !incomplete_prefix(&pending) {
                    return self.malformed_chunk(out, (0, 0, 0, pending.len()), &[]);
                }
                let total = pending.len().saturating_add(chunk.len());
                if total > ceiling {
                    return Err(RuntimeError::budget(
                        "String bytes",
                        ceiling as u64,
                        Some(total as u64),
                    ));
                }
                self.codec_work(total)?;
                let mut joined = self.vector::<u8>(total)?;
                joined.extend_from_slice(&pending);
                joined.extend_from_slice(&chunk);
                match decode_chunk(&joined, pending.len()) {
                    Decoded::Malformed {
                        decoded,
                        at,
                        invalid,
                        pending,
                    } => self.malformed_chunk(out, (decoded, at, invalid, pending), &joined),
                    Decoded::Text { decoded, pending } => {
                        self.codec_work(decoded)?;
                        let text = std::str::from_utf8(&joined[..decoded])
                            .map_err(|_| RuntimeError::InvalidKind)?
                            .to_owned();
                        let text = self.allocate_string(text)?;
                        let result = self.payload_kind(out, 0)?;
                        let decoder_kind = self.field_kind(result, 1)?;
                        let bytes_kind = self.field_kind(decoder_kind, 0)?;
                        let pending = self.wrapped_bytes(bytes_kind, &pending)?;
                        let decoder = self.build_record(decoder_kind, &[pending])?;
                        let result = self.build_record(result, &[text, decoder])?;
                        self.tagged(out, 0, result)
                    }
                }
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    /// `MalformedUtf8` with the text decoded before the subpart, `at`, and
    /// the chunk's and the decoder's bytes in it.
    fn malformed_chunk(
        &mut self,
        out: u32,
        (decoded, at, invalid, pending): (usize, usize, usize, usize),
        joined: &[u8],
    ) -> Result<u64, RuntimeError> {
        self.codec_work(decoded)?;
        let text = std::str::from_utf8(&joined[..decoded])
            .map_err(|_| RuntimeError::InvalidKind)?
            .to_owned();
        let issue = self.payload_kind(out, 1)?;
        let malformed = self.payload_kind(issue, 0)?;
        let text = self.allocate_string(text)?;
        let at = self.string_new_index(self.field_kind(malformed, 1)?, at)?;
        let invalid = self.natural(self.field_kind(malformed, 2)?, invalid)?;
        let pending = self.natural(self.field_kind(malformed, 3)?, pending)?;
        let malformed = self.build_record(malformed, &[text, at, invalid, pending])?;
        let reason = self.tagged(issue, 0, malformed)?;
        self.tagged(out, 1, reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(pending: &[u8], chunk: &[u8]) -> Decoded {
        assert!(incomplete_prefix(pending));
        decode_chunk(&[pending, chunk].concat(), pending.len())
    }
    fn malformed(decoded: usize, at: usize, invalid: usize, pending: usize) -> Decoded {
        Decoded::Malformed {
            decoded,
            at,
            invalid,
            pending,
        }
    }

    #[test]
    fn pending_prefixes_are_proper_prefixes_of_well_formed_sequences() {
        for prefix in [
            &[][..],
            &[0xe2],
            &[0xe2, 0x82],
            &[0xf0, 0x9f, 0x98],
            &[0xc3],
            &[0xf4, 0x8f],
        ] {
            assert!(incomplete_prefix(prefix), "{prefix:x?}");
        }
        for prefix in [
            &[0x41][..],
            &[0xc3, 0xa9],
            &[0x80],
            &[0xc0],
            &[0xe0, 0x80],
            &[0xed, 0xa0],
            &[0xf4, 0x90],
            &[0xf5],
            &[0xf0, 0x9f, 0x98, 0x80],
        ] {
            assert!(!incomplete_prefix(prefix), "{prefix:x?}");
        }
    }

    #[test]
    fn malformed_subparts_report_their_position_in_the_chunk_and_the_pending_bytes() {
        // Pending E2 with chunk 41: the subpart is E2 alone.
        assert_eq!(chunk(&[0xe2], b"A"), malformed(0, 0, 0, 1));
        // Pending E2 with chunk 82 41: the subpart E2 82 crosses the boundary.
        assert_eq!(chunk(&[0xe2], &[0x82, 0x41]), malformed(0, 0, 1, 1));
        // Pending F0 9F with chunk 41.
        assert_eq!(chunk(&[0xf0, 0x9f], b"A"), malformed(0, 0, 0, 2));
        // A malformed sequence inside the chunk.
        assert_eq!(chunk(&[], b"ab\xffc"), malformed(2, 2, 1, 0));
        assert_eq!(
            chunk(&[0xc3], &[0xa9, b'x', 0xe0, 0x80]),
            malformed(3, 2, 1, 0)
        );
        // Overlong forms, surrogate encodings and values above U+10FFFF.
        assert_eq!(chunk(&[], &[0xc0, 0xaf]), malformed(0, 0, 1, 0));
        assert_eq!(chunk(&[], &[0xed, 0xa0, 0x80]), malformed(0, 0, 1, 0));
        assert_eq!(chunk(&[], &[0xf4, 0x90, 0x80, 0x80]), malformed(0, 0, 1, 0));
    }

    #[test]
    fn a_scalar_split_at_every_boundary_decodes_across_two_chunks() {
        let scalar = "😀".as_bytes();
        for split in 1..scalar.len() {
            let Decoded::Text { decoded, pending } = chunk(&[], &scalar[..split]) else {
                panic!("{split}");
            };
            assert_eq!((decoded, pending.as_slice()), (0, &scalar[..split]));
            assert_eq!(
                chunk(&pending, &scalar[split..]),
                Decoded::Text {
                    decoded: scalar.len(),
                    pending: vec![]
                }
            );
        }
        // An empty chunk keeps a valid pending prefix.
        assert_eq!(
            chunk(&[0xe2, 0x82], &[]),
            Decoded::Text {
                decoded: 0,
                pending: vec![0xe2, 0x82]
            }
        );
    }

    #[test]
    fn lossy_sizes_count_three_bytes_per_maximal_subpart() {
        assert_eq!(lossy_size(b"abc"), 3);
        assert_eq!(lossy_size(&[0xff]), 3);
        assert_eq!(lossy_size(&[0xe2, 0x82, 0x41]), 4);
        assert_eq!(lossy_size(&[0xf0, 0x9f, 0x98]), 3);
        for bytes in [
            &[0xe2, 0x82, 0x41][..],
            &[0xc0, 0xaf],
            &[0xf4, 0x90, 0x80, 0x80],
            b"ok",
        ] {
            assert_eq!(lossy_size(bytes), String::from_utf8_lossy(bytes).len());
        }
    }
}
