//! Checked local media publication. Audio owns a graph edge to the original Bytes.
use super::*;
impl Runtime {
    pub fn set_audio_limits(&mut self, limits: AudioLimits) -> Result<(), RuntimeError> {
        if !self.frames.is_empty() {
            return Err(RuntimeError::Internal(
                crate::checks::Check::AudioLimitsRequireAnIdleRuntime,
            ));
        }
        self.audio_limits = limits;
        Ok(())
    }
    pub(super) fn media_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let (a, ak) = args[0];
        match code {
            96 => {
                let encoded = self
                    .byte_buffers
                    .get(&a)
                    .ok_or(RuntimeError::InvalidHandle)?
                    .clone();
                let mut limits = self.audio_limits;
                limits.working_bytes = limits
                    .working_bytes
                    .min(self.heap_budget.saturating_sub(self.charged_bytes));
                match rava_media::decode(encoded, &limits) {
                    Ok(audio) => {
                        self.revised_charge(0, 256)?;
                        let kind = self.payload_kind(out, 0)?;
                        let handle = self.build_record(kind, &[a])?;
                        self.revised_charge(0, 256)?;
                        self.charged_bytes += 256;
                        self.audio_values.insert(handle, audio);
                        self.tagged(out, 0, handle)
                    }
                    Err(issue) => self.failed(
                        out,
                        match issue {
                            rava_media::AudioIssue::UnsupportedContainer => "UnsupportedContainer",
                            rava_media::AudioIssue::UnsupportedCodec => "UnsupportedCodec",
                            rava_media::AudioIssue::MalformedMedia => "MalformedMedia",
                            rava_media::AudioIssue::LimitExceeded => "LimitExceeded",
                            rava_media::AudioIssue::AmbiguousTracks => "AmbiguousTracks",
                        },
                    ),
                }
            }
            97 | 98 => {
                let audio = self
                    .audio_values
                    .get(&a)
                    .ok_or(RuntimeError::InvalidHandle)?;
                let bytes = self.rf(a, ak, 0)?;
                if !std::sync::Arc::ptr_eq(
                    audio.encoded(),
                    self.byte_buffers
                        .get(&bytes)
                        .ok_or(RuntimeError::InvalidHandle)?,
                ) {
                    return Err(RuntimeError::InvalidHandle);
                }
                if code == 98 {
                    return Ok(bytes);
                }
                let info = audio.info().clone();
                let container =
                    self.tagged(self.field_kind(out, 0)?, info.container as usize, 0)?;
                let codec = self.tagged(self.field_kind(out, 1)?, info.codec as usize, 0)?;
                let frames =
                    self.wrapped_int(self.field_kind(out, 2)?, BigInt::from(info.frames))?;
                let rate = self.natural(self.field_kind(out, 3)?, info.rate as usize)?;
                let channels = self.natural(self.field_kind(out, 4)?, info.channels as usize)?;
                let track = self.natural(self.field_kind(out, 5)?, info.selected_track as usize)?;
                let duration = self.wrapped_int(
                    self.field_kind(out, 6)?,
                    BigInt::from(info.duration_nanoseconds),
                )?;
                let identity = self.allocate_string(info.encoded_identity)?;
                self.build_record(
                    out,
                    &[
                        container, codec, frames, rate, channels, track, duration, identity,
                    ],
                )
            }
            99 => {
                if !rava_services::Confidence::contains(self.get_number(a)?) {
                    return self.failed(out, "OutOfRange");
                }
                let confidence = self.build_record(self.payload_kind(out, 0)?, &[a])?;
                self.tagged(out, 0, confidence)
            }
            100 => {
                let value = self.rf(a, ak, 0)?;
                if !rava_services::Confidence::contains(self.get_number(value)?) {
                    return Err(RuntimeError::InvalidKind);
                }
                Ok(value)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const B: u32 = RECORD_KIND_BASE;
    const V: u32 = VARIANT_KIND_BASE;
    fn record(r: &mut Runtime, k: u32, name: &str, fields: &[(&str, u32)]) {
        r.schema_begin(k, fields.len()).unwrap();
        for c in name.chars() {
            r.schema_name(k, None, c as u32).unwrap();
        }
        for (i, (name, ty)) in fields.iter().enumerate() {
            r.schema_field(k, i, *ty).unwrap();
            for c in name.chars() {
                r.schema_name(k, Some(i), c as u32).unwrap();
            }
        }
        r.type_role(k, 33).unwrap();
        for c in name.chars() {
            r.type_label(k, c as u32).unwrap();
        }
    }
    fn variant(r: &mut Runtime, k: u32, label: &str, cases: &[(&str, u32)], role: u32) {
        r.variant_schema_begin(k, cases.len()).unwrap();
        for c in label.split_whitespace().next().unwrap().chars() {
            r.variant_schema_name(k, None, c as u32).unwrap();
        }
        for (i, (name, ty)) in cases.iter().enumerate() {
            r.variant_schema_case(k, i, *ty).unwrap();
            for c in name.chars() {
                r.variant_schema_name(k, Some(i), c as u32).unwrap();
            }
        }
        r.type_role(k, role).unwrap();
        for c in label.chars() {
            r.type_label(k, c as u32).unwrap();
        }
    }
    fn setup() -> Runtime {
        let mut r = Runtime::default();
        record(&mut r, B, "Bytes", &[("_storage", 2)]);
        record(&mut r, B + 1, "Audio", &[("_bytes", B)]);
        variant(
            &mut r,
            V,
            "AudioIssue",
            &[
                ("UnsupportedContainer", NO_PAYLOAD),
                ("UnsupportedCodec", NO_PAYLOAD),
                ("MalformedMedia", NO_PAYLOAD),
                ("LimitExceeded", NO_PAYLOAD),
                ("AmbiguousTracks", NO_PAYLOAD),
            ],
            35,
        );
        variant(
            &mut r,
            V + 1,
            "Outcome of (Audio) because (AudioIssue)",
            &[("Perfect", B + 1), ("Imperfect", V)],
            2,
        );
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        r
    }
    const WAV: &[u8] = include_bytes!("../../rava-media/tests/fixtures/tone.wav");
    #[test]
    fn scope_and_tail_keep_original_bytes() {
        let mut r = setup();
        for _ in 0..128 {
            r.enter().unwrap();
            let bytes = r.wrapped_bytes(B, WAV).unwrap();
            let result = r.collection(96, &[(bytes, B)], V + 1).unwrap();
            let audio = r.variant_payload(result, V + 1, 0, B + 1).unwrap();
            let audio = r.leave(audio, B + 1).unwrap();
            assert_eq!(r.collection(98, &[(audio, B + 1)], B).unwrap(), bytes);
            r.enter().unwrap();
            r.tail_begin().unwrap();
            r.tail_keep(audio).unwrap();
            r.tail_exit().unwrap();
            r.enter().unwrap();
            assert_eq!(r.collection(98, &[(audio, B + 1)], B).unwrap(), bytes);
            r.leave(0, 2).unwrap();
            r.renew(0, 2).unwrap();
            assert_eq!(r.charged_bytes(), 0);
            assert!(r.audio_values.is_empty());
            assert!(r.byte_buffers.is_empty());
        }
    }
    #[test]
    fn opaque_forgery_and_abi_contracts() {
        let mut r = setup();
        let bytes = r.wrapped_bytes(B, WAV).unwrap();
        assert!(r.start_record(B + 1).is_err());
        assert!(r.collection(98, &[(bytes, B)], B).is_err());
        assert!(r.collection(96, &[(bytes, B)], B + 1).is_err());
        assert!(r.collection(96, &[], V + 1).is_err());
        let fake = r.build_record(B + 1, &[bytes]).unwrap();
        assert!(r.collection(98, &[(fake, B + 1)], B).is_err());
        let result = r.collection(96, &[(bytes, B)], V + 1).unwrap();
        let audio = r.variant_payload(result, V + 1, 0, B + 1).unwrap();
        assert!(r.project_record(audio, B + 1, 0, B).is_err());
        r.audio_values.insert(fake, r.audio_values[&audio].clone());
        let other = r.wrapped_bytes(B, WAV).unwrap();
        let forged = r.build_record(B + 1, &[other]).unwrap();
        r.audio_values
            .insert(forged, r.audio_values[&audio].clone());
        assert!(r.collection(98, &[(forged, B + 1)], B).is_err());
    }
    #[test]
    fn allocation_failure_rolls_back_audio_and_buffers() {
        let mut r = setup();
        let bytes = r.wrapped_bytes(B, WAV).unwrap();
        let baseline = r.charged_bytes();
        let live = r.live_values();
        let budget = r.heap_budget;
        // Force failure after checked media exists, during result construction.
        for extra in [0, 32, 256, 512] {
            r.heap_budget = baseline + extra;
            let result = r.collection(96, &[(bytes, B)], V + 1);
            if result.is_ok() {
                r.renew(bytes, B).unwrap();
            }
            assert_eq!(r.charged_bytes(), baseline);
            assert_eq!(r.live_values(), live);
            assert!(r.audio_values.is_empty());
            assert_eq!(r.byte_buffers.len(), 1);
        }
        r.heap_budget = budget;
        r.limits.values = live + 1;
        assert!(r.collection(96, &[(bytes, B)], V + 1).is_err());
        assert_eq!(r.charged_bytes(), baseline);
        assert!(r.audio_values.is_empty());
        r.limits.values = Limits::default().values;
        r.leave(0, 2).unwrap();
        assert_eq!(r.charged_bytes(), 0);
    }
}
