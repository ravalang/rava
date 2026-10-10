//! Strict, policy-explicit binary representations (Design 119).
use super::string_unicode::Meter;
use super::*;
use num_traits::{Signed, ToPrimitive};

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL_SAFE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

#[derive(Debug, PartialEq, Eq)]
enum DecodeIssue {
    Scalar(usize),
    Padding(usize),
    Length,
    Bits(usize),
}
fn hex_digit(c: char) -> Option<u8> {
    match c {
        '0'..='9' => Some(c as u8 - b'0'),
        'a'..='f' => Some(c as u8 - b'a' + 10),
        'A'..='F' => Some(c as u8 - b'A' + 10),
        _ => None,
    }
}
fn base64_digit(c: char, url: bool) -> Option<u8> {
    match c {
        'A'..='Z' => Some(c as u8 - b'A'),
        'a'..='z' => Some(c as u8 - b'a' + 26),
        '0'..='9' => Some(c as u8 - b'0' + 52),
        '+' if !url => Some(62),
        '/' if !url => Some(63),
        '-' if url => Some(62),
        '_' if url => Some(63),
        _ => None,
    }
}
fn decode_hex(
    input: &str,
    meter: &mut Meter<'_>,
) -> Result<Result<Vec<u8>, DecodeIssue>, RuntimeError> {
    for (index, scalar) in input.chars().enumerate() {
        meter.ticks(scalar.len_utf8())?;
        if hex_digit(scalar).is_none() {
            return Ok(Err(DecodeIssue::Scalar(index)));
        }
    }
    if !input.len().is_multiple_of(2) {
        return Ok(Err(DecodeIssue::Length));
    }
    let mut output = meter.vector(input.len() / 2)?;
    for chunk in input.as_bytes().chunks_exact(2) {
        meter.ticks(3)?;
        output.push(
            (hex_digit(chunk[0] as char).unwrap() << 4) | hex_digit(chunk[1] as char).unwrap(),
        );
    }
    Ok(Ok(output))
}
fn decode_base64(
    input: &str,
    url: bool,
    padded: bool,
    meter: &mut Meter<'_>,
) -> Result<Result<Vec<u8>, DecodeIssue>, RuntimeError> {
    let mut first_pad = None;
    for (index, scalar) in input.chars().enumerate() {
        meter.ticks(scalar.len_utf8())?;
        if scalar == '=' {
            if !padded {
                return Ok(Err(DecodeIssue::Padding(index)));
            }
            first_pad.get_or_insert(index);
        } else if base64_digit(scalar, url).is_none() {
            return Ok(Err(DecodeIssue::Scalar(index)));
        } else if first_pad.is_some() {
            return Ok(Err(DecodeIssue::Padding(index)));
        }
    }
    // Every accepted scalar is ASCII, so scalar and byte indexes now coincide.
    let data = first_pad.unwrap_or(input.len());
    let padding = input.len() - data;
    if padding > 2 {
        return Ok(Err(DecodeIssue::Padding(data + 2)));
    }
    let remainder = data % 4;
    if remainder == 1
        || padded && (!input.len().is_multiple_of(4) || (4 - remainder) % 4 != padding)
    {
        return Ok(Err(DecodeIssue::Length));
    }
    if remainder != 0 {
        meter.tick()?;
        let last = base64_digit(input.as_bytes()[data - 1] as char, url).unwrap();
        let mask = if remainder == 2 { 15 } else { 3 };
        if last & mask != 0 {
            return Ok(Err(DecodeIssue::Bits(data - 1)));
        }
    }
    let length = data / 4 * 3 + remainder.saturating_sub(1);
    let mut output = meter.vector(length)?;
    for chunk in input.as_bytes()[..data].chunks(4) {
        meter.ticks(chunk.len() + chunk.len() - 1)?;
        let mut packed = 0u32;
        for byte in chunk {
            packed = (packed << 6) | u32::from(base64_digit(*byte as char, url).unwrap());
        }
        packed <<= (4 - chunk.len()) * 6;
        output.push((packed >> 16) as u8);
        if chunk.len() >= 3 {
            output.push((packed >> 8) as u8);
        }
        if chunk.len() == 4 {
            output.push(packed as u8);
        }
    }
    Ok(Ok(output))
}

impl Runtime {
    fn binary_policy(&self, arg: (u64, u32), maximum: usize) -> Result<usize, RuntimeError> {
        let case = self.variant(arg.0, arg.1)?.case;
        if case < maximum {
            Ok(case)
        } else {
            Err(RuntimeError::InvalidKind)
        }
    }
    fn binary_size_issue(
        &mut self,
        out: u32,
        expected: usize,
        actual: usize,
    ) -> Result<u64, RuntimeError> {
        let issue = self.payload_kind(out, 1)?;
        let size = self.payload_kind(issue, 0)?;
        let a = self.natural(self.field_kind(size, 0)?, expected)?;
        let b = self.natural(self.field_kind(size, 1)?, actual)?;
        let size = self.build_record(size, &[a, b])?;
        let issue = self.tagged(issue, 0, size)?;
        self.tagged(out, 1, issue)
    }
    pub(super) fn binary_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::binary::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        self.numeric_poll()?;
        match code {
            279 | 281 => {
                let octets = self.octets(args[0].0)?;
                let mode = self.binary_policy(args[1], 2)?;
                let padded = code == 281 && self.binary_policy(args[2], 2)? == 0;
                let length = if code == 279 {
                    octets.len().checked_mul(2)
                } else if padded {
                    octets.len().div_ceil(3).checked_mul(4)
                } else {
                    octets.len().checked_mul(4).map(|n| n.div_ceil(3))
                }
                .ok_or_else(|| {
                    RuntimeError::budget("String bytes", self.budgets.string_bytes as u64, None)
                })?;
                if length > self.budgets.string_bytes {
                    return Err(RuntimeError::budget(
                        "String bytes",
                        self.budgets.string_bytes as u64,
                        Some(length as u64),
                    ));
                }
                let mut output = self.vector::<u8>(length)?;
                self.revised_charge(0, 128usize.saturating_add(length.saturating_mul(2)))?;
                if code == 279 {
                    let alphabet = if mode == 0 {
                        b"0123456789abcdef"
                    } else {
                        b"0123456789ABCDEF"
                    };
                    for byte in octets.iter() {
                        self.codec_work(3)?;
                        output.extend_from_slice(&[
                            alphabet[(byte >> 4) as usize],
                            alphabet[(byte & 15) as usize],
                        ]);
                    }
                } else {
                    let alphabet = if mode == 0 { STANDARD } else { URL_SAFE };
                    for chunk in octets.chunks(3) {
                        self.codec_work(chunk.len() + if padded { 4 } else { chunk.len() + 1 })?;
                        let packed = (u32::from(chunk[0]) << 16)
                            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
                            | u32::from(*chunk.get(2).unwrap_or(&0));
                        output.push(alphabet[(packed >> 18) as usize]);
                        output.push(alphabet[((packed >> 12) & 63) as usize]);
                        if chunk.len() >= 2 {
                            output.push(alphabet[((packed >> 6) & 63) as usize]);
                        } else if padded {
                            output.push(b'=');
                        }
                        if chunk.len() == 3 {
                            output.push(alphabet[(packed & 63) as usize]);
                        } else if padded {
                            output.push(b'=');
                        }
                    }
                }
                self.allocate_string(
                    String::from_utf8(output).map_err(|_| RuntimeError::InvalidKind)?,
                )
            }
            280 | 282 => {
                let url = code == 282 && self.binary_policy(args[1], 2)? == 1;
                let padded = code == 282 && self.binary_policy(args[2], 2)? == 0;
                let decoded = self.string_read(args[0].0, None, |input, _, meter| {
                    if code == 280 {
                        decode_hex(input, meter)
                    } else {
                        decode_base64(input, url, padded, meter)
                    }
                })?;
                match decoded {
                    Ok(bytes) => {
                        // The parser's admitted scratch remains live during publication.
                        self.temporary(bytes.len(), 1)?;
                        let value = self.wrapped_bytes(self.payload_kind(out, 0)?, &bytes)?;
                        self.tagged(out, 0, value)
                    }
                    Err(error) => {
                        let (case, at) = match error {
                            DecodeIssue::Scalar(at) => (0, Some(at)),
                            DecodeIssue::Padding(at) => (1, Some(at)),
                            DecodeIssue::Length => (if code == 280 { 1 } else { 2 }, None),
                            DecodeIssue::Bits(at) => (3, Some(at)),
                        };
                        let kind = self.payload_kind(out, 1)?;
                        let payload = if let Some(at) = at {
                            self.string_new_index(self.payload_kind(kind, case)?, at)?
                        } else {
                            0
                        };
                        let reason = self.tagged(kind, case, payload)?;
                        self.tagged(out, 1, reason)
                    }
                }
            }
            283 | 284 => {
                let width = self.binary_policy(args[1], 5)?;
                let bytes = 1usize << width;
                let signed = self.binary_policy(args[2], 2)? == 1;
                let little = self.binary_policy(args[3], 2)? == 1;
                if code == 283 {
                    let value = self.get(args[0].0)?;
                    let bits = bytes * 8;
                    let representation = if signed {
                        value
                            .to_i128()
                            .filter(|n| {
                                bits == 128
                                    || (*n >= -(1i128 << (bits - 1)) && *n < (1i128 << (bits - 1)))
                            })
                            .map(|n| n as u128)
                    } else if value.is_negative() {
                        None
                    } else {
                        value
                            .to_u128()
                            .filter(|n| bits == 128 || *n < (1u128 << bits))
                    };
                    let Some(representation) = representation else {
                        return self.failed(out, "OutOfRange");
                    };
                    self.codec_work(bytes)?;
                    let buffer = if little {
                        representation.to_le_bytes()
                    } else {
                        representation.to_be_bytes()
                    };
                    let slice = if little {
                        &buffer[..bytes]
                    } else {
                        &buffer[16 - bytes..]
                    };
                    let value = self.wrapped_bytes(self.payload_kind(out, 0)?, slice)?;
                    self.tagged(out, 0, value)
                } else {
                    let input = self.octets(args[0].0)?;
                    if input.len() != bytes {
                        return self.binary_size_issue(out, bytes, input.len());
                    }
                    self.codec_work(bytes)?;
                    let negative = signed && input[if little { bytes - 1 } else { 0 }] & 128 != 0;
                    let mut buffer = [if negative { 255 } else { 0 }; 16];
                    if little {
                        buffer[..bytes].copy_from_slice(&input);
                    } else {
                        buffer[16 - bytes..].copy_from_slice(&input);
                    }
                    let raw = if little {
                        u128::from_le_bytes(buffer)
                    } else {
                        u128::from_be_bytes(buffer)
                    };
                    self.numeric_scratch(128, 1)?;
                    let value = if signed {
                        BigInt::from(raw as i128)
                    } else {
                        BigInt::from(raw)
                    };
                    let value = self.allocate(value)?;
                    self.tagged(out, 0, value)
                }
            }
            285 | 286 => {
                let little = self.binary_policy(args[1], 2)? == 1;
                if code == 285 {
                    let bits = self.float(args[0].0, args[0].1)?.to_bits();
                    self.codec_work(8)?;
                    self.wrapped_bytes(
                        out,
                        &if little {
                            bits.to_le_bytes()
                        } else {
                            bits.to_be_bytes()
                        },
                    )
                } else {
                    let input = self.octets(args[0].0)?;
                    if input.len() != 8 {
                        return self.binary_size_issue(out, 8, input.len());
                    }
                    self.codec_work(8)?;
                    let bytes: [u8; 8] = input
                        .as_ref()
                        .try_into()
                        .map_err(|_| RuntimeError::InvalidKind)?;
                    let bits = if little {
                        u64::from_le_bytes(bytes)
                    } else {
                        u64::from_be_bytes(bytes)
                    };
                    let value =
                        self.wrapped_float(self.payload_kind(out, 0)?, f64::from_bits(bits))?;
                    self.tagged(out, 0, value)
                }
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn meter(steps: &mut u64, available: usize) -> Meter<'_> {
        Meter {
            steps,
            maximum_steps: None,
            available,
            scratch: 0,
            string_bytes: 1_048_576,
            cancellation: None,
        }
    }
    #[test]
    fn strict_decoding_orders_failures_before_output_admission() {
        for (text, expected) in [
            ("Zg===", DecodeIssue::Padding(4)),
            ("A===", DecodeIssue::Padding(3)),
            ("Zg=", DecodeIssue::Length),
            ("Zg===!", DecodeIssue::Scalar(5)),
            ("Zh==", DecodeIssue::Bits(1)),
            ("Zm9=", DecodeIssue::Bits(2)),
            ("AAé=", DecodeIssue::Scalar(2)),
            ("A=é", DecodeIssue::Scalar(2)),
        ] {
            let mut steps = 0;
            let mut m = meter(&mut steps, 0);
            assert_eq!(
                decode_base64(text, false, true, &mut m).unwrap(),
                Err(expected),
                "{text}"
            );
            assert_eq!(m.scratch, 0);
        }
        let mut steps = 0;
        let mut m = meter(&mut steps, 0);
        assert_eq!(
            decode_hex("00é", &mut m).unwrap(),
            Err(DecodeIssue::Scalar(2))
        );
        assert_eq!(decode_hex("000", &mut m).unwrap(), Err(DecodeIssue::Length));
        assert_eq!(m.scratch, 0);
        assert!(matches!(
            decode_hex("00", &mut m),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "String scratch bytes",
                ..
            }))
        ));
    }
    #[test]
    fn decoding_observes_cancellation_and_exact_scratch_limit() {
        let token = rava_host::transport::Cancellation::default();
        token.cancel();
        let mut steps = 0;
        let mut m = meter(&mut steps, 65536);
        m.cancellation = Some(&token);
        assert_eq!(
            decode_base64(&"A".repeat(65536), false, false, &mut m),
            Err(RuntimeError::TaskCancelled)
        );
        let mut steps = 0;
        let mut m = meter(&mut steps, 2);
        assert_eq!(
            decode_base64("Zm8=", false, true, &mut m).unwrap().unwrap(),
            b"fo"
        );
        assert_eq!(m.scratch, 2);
        let mut steps = 0;
        assert!(matches!(
            decode_base64("Zm8=", false, true, &mut meter(&mut steps, 1)),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "String scratch bytes",
                ..
            }))
        ));
    }
    #[test]
    fn oversized_read_reports_size_with_less_headroom_than_an_input_copy() {
        use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind};
        let mut r = Runtime::new(Limits::default());
        let nat = RECORD_KIND_BASE;
        let bytes = RECORD_KIND_BASE + 1;
        let size = RECORD_KIND_BASE + 2;
        let width = VARIANT_KIND_BASE;
        let sign = VARIANT_KIND_BASE + 1;
        let order = VARIANT_KIND_BASE + 2;
        let issue = VARIANT_KIND_BASE + 3;
        let outcome = VARIANT_KIND_BASE + 4;
        let hex_issue = VARIANT_KIND_BASE + 5;
        let decoded = VARIANT_KIND_BASE + 6;
        let index = RECORD_KIND_BASE + 3;
        let key = |name: &str, standard: bool, kind| SymbolKey {
            module: if standard {
                ModuleIdentity::Standard {
                    bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                    domain: "Rava.Binary".into(),
                }
            } else {
                ModuleIdentity::Core {
                    catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                }
            },
            kind,
            name: vec![name.into()],
        };
        for (kind, name, role, standard, fields) in [
            (nat, "Nat", 6, false, vec![("value", 0)]),
            (bytes, "Bytes", 33, false, vec![("_storage", 2)]),
            (
                size,
                "BinarySize",
                0,
                true,
                vec![("expected", nat), ("actual", nat)],
            ),
            (index, "Index", 7, false, vec![("value", nat)]),
        ] {
            r.schema_begin(kind, fields.len()).unwrap();
            for c in name.chars() {
                r.schema_name(kind, None, c as u32).unwrap();
            }
            for (i, (name, k)) in fields.into_iter().enumerate() {
                r.schema_field(kind, i, k).unwrap();
                for c in name.chars() {
                    r.schema_name(kind, Some(i), c as u32).unwrap();
                }
            }
            let declaration = key(
                name,
                standard,
                if standard {
                    SymbolKind::Record
                } else {
                    SymbolKind::Builtin
                },
            );
            r.type_role(kind, role).unwrap();
            for c in name.chars() {
                r.type_label(kind, c as u32).unwrap();
            }
            r.type_nominal(
                kind,
                rava_core::NominalIdentity {
                    declaration: declaration.clone(),
                    arguments: vec![],
                    public: true,
                },
            )
            .unwrap();
            r.type_form(
                kind,
                InlineType::Named {
                    declaration,
                    arguments: vec![],
                    opaque: role == 33,
                },
                None,
            )
            .unwrap();
        }
        for (kind, name, role, cases) in [
            (
                width,
                "IntegerWidth",
                0,
                vec![
                    ("Bits8", NO_PAYLOAD),
                    ("Bits16", NO_PAYLOAD),
                    ("Bits32", NO_PAYLOAD),
                    ("Bits64", NO_PAYLOAD),
                    ("Bits128", NO_PAYLOAD),
                ],
            ),
            (
                sign,
                "Signedness",
                0,
                vec![("Unsigned", NO_PAYLOAD), ("Signed", NO_PAYLOAD)],
            ),
            (
                order,
                "ByteOrder",
                0,
                vec![("BigEndian", NO_PAYLOAD), ("LittleEndian", NO_PAYLOAD)],
            ),
            (issue, "BinarySizeIssue", 0, vec![("WrongSize", size)]),
            (
                outcome,
                "Outcome",
                2,
                vec![("Perfect", 0), ("Imperfect", issue)],
            ),
            (
                hex_issue,
                "HexIssue",
                0,
                vec![("InvalidScalar", index), ("OddLength", NO_PAYLOAD)],
            ),
            (
                decoded,
                "Outcome",
                2,
                vec![("Perfect", bytes), ("Imperfect", hex_issue)],
            ),
        ] {
            r.variant_schema_begin(kind, cases.len()).unwrap();
            let schema_name = if kind == decoded {
                "DecodedBytes"
            } else {
                name
            };
            for c in schema_name.chars() {
                r.variant_schema_name(kind, None, c as u32).unwrap();
            }
            for (i, (name, k)) in cases.into_iter().enumerate() {
                r.variant_schema_case(kind, i, k).unwrap();
                for c in name.chars() {
                    r.variant_schema_name(kind, Some(i), c as u32).unwrap();
                }
            }
            let declaration = key(
                name,
                role == 0,
                if role == 0 {
                    SymbolKind::Variant
                } else {
                    SymbolKind::Builtin
                },
            );
            r.type_role(kind, role).unwrap();
            for c in name.chars() {
                r.type_label(kind, c as u32).unwrap();
            }
            let arguments = if kind == decoded {
                vec![bytes, hex_issue]
            } else if role == 2 {
                vec![0, issue]
            } else {
                vec![]
            };
            let forms = if role == 2 {
                vec![
                    InlineType::Named {
                        declaration: key(
                            if kind == decoded { "Bytes" } else { "Int" },
                            false,
                            SymbolKind::Builtin,
                        ),
                        arguments: vec![],
                        opaque: kind == decoded,
                    },
                    InlineType::Named {
                        declaration: key(
                            if kind == decoded {
                                "HexIssue"
                            } else {
                                "BinarySizeIssue"
                            },
                            true,
                            SymbolKind::Variant,
                        ),
                        arguments: vec![],
                        opaque: false,
                    },
                ]
            } else {
                vec![]
            };
            r.type_nominal(
                kind,
                rava_core::NominalIdentity {
                    declaration: declaration.clone(),
                    arguments,
                    public: true,
                },
            )
            .unwrap();
            r.type_form(
                kind,
                InlineType::Named {
                    declaration,
                    arguments: forms,
                    opaque: false,
                },
                None,
            )
            .unwrap();
        }
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        let input = r.wrapped_bytes(bytes, &vec![0; 2_097_152]).unwrap();
        let width_value = r.tagged(width, 0, 0).unwrap();
        let sign_value = r.tagged(sign, 0, 0).unwrap();
        let order_value = r.tagged(order, 0, 0).unwrap();
        let original = r.octets(input).unwrap();
        r.heap_budget = r.charged_bytes + 4096;
        let value = r
            .collection(
                284,
                &[
                    (input, bytes),
                    (width_value, width),
                    (sign_value, sign),
                    (order_value, order),
                ],
                outcome,
            )
            .unwrap();
        assert_eq!(r.variant(value, outcome).unwrap().case, 1);
        let reason = r.variant_payload(value, outcome, 1, issue).unwrap();
        let detail = r.variant_payload(reason, issue, 0, size).unwrap();
        let actual = r.rf(detail, size, 1).unwrap();
        assert_eq!(r.ri(actual, nat).unwrap(), BigInt::from(2_097_152));
        assert!(std::sync::Arc::ptr_eq(&original, &r.octets(input).unwrap()));
        assert_eq!(r.collection_temporary, 0);
        let live = r.live_values();
        r.heap_budget = r.charged_bytes;
        assert!(matches!(
            r.collection(
                284,
                &[
                    (input, bytes),
                    (width_value, width),
                    (sign_value, sign),
                    (order_value, order)
                ],
                outcome
            ),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(r.live_values(), live);
        assert_eq!(r.collection_temporary, 0);
        r.heap_budget = 64 * 1024 * 1024;
        let text = r.allocate_string("666f".into()).unwrap();
        let live = r.live_values();
        let charged = r.charged_bytes;
        let buffers = r.byte_buffers.len();
        r.limits.values = live + 1;
        let error = r.collection(280, &[(text, 4)], decoded).unwrap_err();
        assert_eq!(
            error,
            RuntimeError::budget(
                "live managed values",
                (live + 1) as u64,
                Some((live + 2) as u64)
            )
        );
        assert_eq!(r.live_values(), live);
        assert_eq!(r.charged_bytes, charged);
        assert_eq!(r.byte_buffers.len(), buffers);
        assert_eq!(r.collection_temporary, 0);
        assert_eq!(r.get_string(text).unwrap(), "666f");
    }
}
