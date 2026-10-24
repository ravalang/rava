//! `Rava.Decisions` on both engines: questions and evidence read from Rava values, the host's
//! call through the provider grant, and the answers built back as Rava values; checked images.
use super::*;
use rava_services::intelligence::*;

/// The most bytes an image may have.
const MAXIMUM_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const FORMATS: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// The format case (Png, Jpeg, Gif, Webp) and the width and height an image's header gives.
fn image_header(bytes: &[u8]) -> Result<(usize, u32, u32), &'static str> {
    let be16 = |at: usize| {
        bytes
            .get(at..at + 2)
            .map(|b| u32::from(u16::from_be_bytes([b[0], b[1]])))
    };
    let le16 = |at: usize| {
        bytes
            .get(at..at + 2)
            .map(|b| u32::from(u16::from_le_bytes([b[0], b[1]])))
    };
    let be32 = |at: usize| {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let le24 = |at: usize| {
        bytes
            .get(at..at + 3)
            .map(|b| u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16)
    };
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return match (bytes.get(12..16), be32(16), be32(20)) {
            (Some(b"IHDR"), Some(w), Some(h)) if w > 0 && h > 0 => Ok((0, w, h)),
            _ => Err("Damaged"),
        };
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        let mut at = 2;
        while at + 4 <= bytes.len() {
            if bytes[at] != 0xFF {
                return Err("Damaged");
            }
            let marker = bytes[at + 1];
            let length = be16(at + 2).ok_or("Damaged")? as usize;
            if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
                return match (be16(at + 5), be16(at + 7)) {
                    (Some(h), Some(w)) if w > 0 && h > 0 => Ok((1, w, h)),
                    _ => Err("Damaged"),
                };
            }
            if length < 2 {
                return Err("Damaged");
            }
            at += 2 + length;
        }
        return Err("Damaged");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return match (le16(6), le16(8)) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Ok((2, w, h)),
            _ => Err("Damaged"),
        };
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        let size = match bytes.get(12..16) {
            Some(b"VP8X") => le24(24).zip(le24(27)).map(|(w, h)| (w + 1, h + 1)),
            Some(b"VP8L") => bytes.get(21..25).map(|b| {
                let bits = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                ((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1)
            }),
            Some(b"VP8 ") => le16(26)
                .zip(le16(28))
                .map(|(w, h)| (w & 0x3FFF, h & 0x3FFF)),
            _ => None,
        };
        return match size {
            Some((w, h)) if w > 0 && h > 0 => Ok((3, w, h)),
            _ => Err("Damaged"),
        };
    }
    if bytes.is_empty() {
        return Err("Damaged");
    }
    Err("UnsupportedFormat")
}

impl Runtime {
    pub(super) fn decisions_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let kinds: Vec<_> = args.iter().map(|p| p.1).collect();
        rava_core::decisions::validate_operation(self, code, &kinds, out)
            .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let op = rava_core::decisions::OPERATIONS
            .iter()
            .find(|op| op.code == code)
            .ok_or(RuntimeError::InvalidKind)?;
        let allowed = self.effect_frames.last().copied().unwrap_or(0);
        if op.effects & !allowed != 0 {
            return Err(RuntimeError::Host(rava_host::HostError::effects(
                op.name,
                effect_names(op.effects),
                effect_names(allowed),
            )));
        }
        self.tick()?;
        match code {
            442 => self.decide(args, out),
            443 => self.decode_image(args, out),
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    fn decode_image(&mut self, args: &[(u64, u32)], out: u32) -> Result<u64, RuntimeError> {
        let (bytes_value, bytes_kind) = args[0];
        let bytes = self.byte_data(bytes_value, bytes_kind)?;
        if bytes.len() > MAXIMUM_IMAGE_BYTES {
            return self.failed(out, "TooLarge");
        }
        let (format, width, height) = match image_header(&bytes) {
            Ok(header) => header,
            Err(issue) => return self.failed(out, issue),
        };
        let image = self.payload_kind(out, 0)?;
        let format_kind = self.field_kind(image, 0)?;
        let format = self.new_variant(format_kind, format, 0, NO_PAYLOAD)?;
        let width = self.natural(self.field_kind(image, 1)?, width as usize)?;
        let height = self.natural(self.field_kind(image, 2)?, height as usize)?;
        let copy = self.wrapped_bytes(self.field_kind(image, 3)?, &bytes)?;
        let value = self.build_record(image, &[format, width, height, copy])?;
        self.tagged(out, 0, value)
    }

    /// An image value as the service sends it.
    fn decision_image(&mut self, value: u64, kind: u32) -> Result<DecisionImage, RuntimeError> {
        let format_kind = self.field_kind(kind, 0)?;
        let case = self.variant(self.rf(value, kind, 0)?, format_kind)?.case;
        let media_type = FORMATS.get(case).ok_or(RuntimeError::InvalidKind)?;
        let bytes_kind = self.field_kind(kind, 3)?;
        let bytes = self.byte_data(self.rf(value, kind, 3)?, bytes_kind)?;
        Ok(DecisionImage {
            media_type: (*media_type).into(),
            bytes,
        })
    }
    fn optional_image(
        &mut self,
        value: u64,
        kind: u32,
    ) -> Result<Option<DecisionImage>, RuntimeError> {
        let option = self.variant(value, kind)?;
        match (option.case, option.payload) {
            (0, Some(payload)) => {
                let image_kind = self.payload_kind(kind, 0)?;
                Ok(Some(self.decision_image(payload, image_kind)?))
            }
            _ => Ok(None),
        }
    }
    fn text_of(&mut self, value: u64) -> Result<String, RuntimeError> {
        Ok(self.get_string(value)?.to_owned())
    }
    fn pairs(&mut self, list: u64, kind: u32) -> Result<Vec<(String, String)>, RuntimeError> {
        let element = self.list_shape(kind)?.1;
        let mut out = Vec::new();
        for item in self.list_values(list, kind)? {
            let first = self.text_of(self.rf(item, element, 0)?)?;
            let second = self.text_of(self.rf(item, element, 1)?)?;
            out.push((first, second));
        }
        Ok(out)
    }
    fn decision_question(
        &mut self,
        value: u64,
        kind: u32,
    ) -> Result<DecisionQuestion, RuntimeError> {
        let variant = self.variant(value, kind)?;
        let (case, payload) = (
            variant.case,
            variant.payload.ok_or(RuntimeError::InvalidKind)?,
        );
        let record = self.payload_kind(kind, case)?;
        let name = self.text_of(self.rf(payload, record, 0)?)?;
        let ask = self.text_of(self.rf(payload, record, 1)?)?;
        Ok(match case {
            0 => {
                let image =
                    self.optional_image(self.rf(payload, record, 2)?, self.field_kind(record, 2)?)?;
                DecisionQuestion::Predicate { name, ask, image }
            }
            1 => {
                let choices =
                    self.pairs(self.rf(payload, record, 2)?, self.field_kind(record, 2)?)?;
                let image =
                    self.optional_image(self.rf(payload, record, 3)?, self.field_kind(record, 3)?)?;
                DecisionQuestion::Choice {
                    name,
                    ask,
                    choices,
                    image,
                }
            }
            2 => {
                let levels =
                    self.pairs(self.rf(payload, record, 2)?, self.field_kind(record, 2)?)?;
                let image =
                    self.optional_image(self.rf(payload, record, 3)?, self.field_kind(record, 3)?)?;
                DecisionQuestion::Score {
                    name,
                    ask,
                    levels,
                    image,
                }
            }
            _ => return Err(RuntimeError::InvalidKind),
        })
    }
    fn decision_evidence(
        &mut self,
        value: u64,
        kind: u32,
    ) -> Result<DecisionEvidence, RuntimeError> {
        let variant = self.variant(value, kind)?;
        let (case, payload) = (
            variant.case,
            variant.payload.ok_or(RuntimeError::InvalidKind)?,
        );
        let payload_kind = self.payload_kind(kind, case)?;
        Ok(match case {
            0 => {
                let text = self.text_projection(payload, payload_kind)?;
                self.temporary(text.len(), 1)?;
                DecisionEvidence::Words(text)
            }
            1 => DecisionEvidence::Picture(self.decision_image(payload, payload_kind)?),
            2 => {
                let rendered = self.json_operation(68, &[(payload, payload_kind)], 4)?;
                DecisionEvidence::Data(self.text_of(rendered)?)
            }
            _ => return Err(RuntimeError::InvalidKind),
        })
    }

    fn decide(&mut self, args: &[(u64, u32)], out: u32) -> Result<u64, RuntimeError> {
        let (questions_value, questions_kind) = args[0];
        let (evidence_value, evidence_kind) = args[1];
        let (grant_value, grant_kind) = args[2];
        let question_kind = self.list_shape(questions_kind)?.1;
        let mut questions = Vec::new();
        for item in self.list_values(questions_value, questions_kind)? {
            questions.push(self.decision_question(item, question_kind)?);
        }
        let item_kind = self.list_shape(evidence_kind)?.1;
        let mut evidence = Vec::new();
        for item in self.list_values(evidence_value, evidence_kind)? {
            evidence.push(self.decision_evidence(item, item_kind)?);
        }
        let provider =
            match self.grant_value(grant_value, grant_kind, rava_host::Kind::ProviderGrant) {
                Ok(grant) => self
                    .host
                    .configure_provider(grant, rava_host::providers::ServiceKind::Decision),
                Err(_) => Err(rava_host::providers::InitializationIssue::Denied),
            };
        let provider = match provider {
            Ok(provider) => provider,
            Err(issue) => {
                use rava_host::providers::InitializationIssue::*;
                return self.failed(
                    out,
                    match issue {
                        MissingCredential => "MissingCredential",
                        Denied => "Denied",
                        AdapterUnavailable | IncompatibleVersion | InvalidConfiguration
                        | UnsupportedFeature => "InvalidConfiguration",
                    },
                );
            }
        };
        let mut limits = self.service_limits;
        limits.scratch_bytes = limits.scratch_bytes.min(
            self.heap_budget
                .saturating_sub(self.charged_bytes)
                .saturating_sub(self.collection_temporary),
        );
        if limits.scratch_bytes == 0 {
            return Err(RuntimeError::budget(
                "available service temporary bytes",
                0,
                None,
            ));
        }
        self.task_external_started();
        let cancellation = self.task_cancellation();
        match self
            .host
            .decide(provider, &questions, &evidence, limits, cancellation)
        {
            Ok(value) => {
                let value = self.import_decisions(self.payload_kind(out, 0)?, &value)?;
                self.tagged(out, 0, value)
            }
            Err(issue) => {
                let issue = self.import_decision_issue(self.payload_kind(out, 1)?, issue)?;
                self.tagged(out, 1, issue)
            }
        }
    }

    fn likelihoods(
        &mut self,
        kind: u32,
        rows: &[(String, BigRational)],
    ) -> Result<u64, RuntimeError> {
        let element = self.list_shape(kind)?.1;
        let mut values = Vec::new();
        for (value, probability) in rows {
            let value = self.allocate_string(value.clone())?;
            let probability = self.allocate_number(probability.clone())?;
            values.push(self.build_record(element, &[value, probability])?);
        }
        self.build_list(kind, &values)
    }
    fn import_decisions(&mut self, kind: u32, value: &DecisionsValue) -> Result<u64, RuntimeError> {
        let list_kind = self.field_kind(kind, 0)?;
        let answer_kind = self.list_shape(list_kind)?.1;
        let mut answers = Vec::new();
        for answer in &value.answers {
            let built = match answer {
                DecisionAnswer::Probability { name, probability } => {
                    let record = self.payload_kind(answer_kind, 0)?;
                    let name = self.allocate_string(name.clone())?;
                    let probability = self.allocate_number(probability.clone())?;
                    let payload = self.build_record(record, &[name, probability])?;
                    self.tagged(answer_kind, 0, payload)?
                }
                DecisionAnswer::Chosen {
                    name,
                    choice,
                    probabilities,
                    confidence,
                } => {
                    let record = self.payload_kind(answer_kind, 1)?;
                    let name = self.allocate_string(name.clone())?;
                    let choice = self.allocate_string(choice.clone())?;
                    let rows = self.likelihoods(self.field_kind(record, 2)?, probabilities)?;
                    let confidence = self.allocate_number(confidence.clone())?;
                    let payload = self.build_record(record, &[name, choice, rows, confidence])?;
                    self.tagged(answer_kind, 1, payload)?
                }
                DecisionAnswer::Scored {
                    name,
                    score,
                    probabilities,
                    confidence,
                } => {
                    let record = self.payload_kind(answer_kind, 2)?;
                    let name = self.allocate_string(name.clone())?;
                    let score = self.allocate_number(score.clone())?;
                    let rows = self.likelihoods(self.field_kind(record, 2)?, probabilities)?;
                    let confidence = self.allocate_number(confidence.clone())?;
                    let payload = self.build_record(record, &[name, score, rows, confidence])?;
                    self.tagged(answer_kind, 2, payload)?
                }
                DecisionAnswer::Declined { name } => {
                    let name = self.allocate_string(name.clone())?;
                    self.tagged(answer_kind, 3, name)?
                }
            };
            answers.push(built);
        }
        let answers = self.build_list(list_kind, &answers)?;
        let provenance = self.import_provenance(self.field_kind(kind, 1)?, &value.provenance)?;
        self.build_record(kind, &[answers, provenance])
    }
    fn import_decision_issue(
        &mut self,
        kind: u32,
        issue: DecisionIssue,
    ) -> Result<u64, RuntimeError> {
        match issue {
            DecisionIssue::InvalidQuestion { name, problem } => {
                let record = self.service_case_kind(kind, "InvalidQuestion")?;
                let name = self.allocate_string(name)?;
                let problem = self.allocate_string(problem)?;
                let payload = self.build_record(record, &[name, problem])?;
                self.service_case(kind, "InvalidQuestion", payload)
            }
            DecisionIssue::InvalidCredential => self.service_case(kind, "InvalidCredential", 0),
            DecisionIssue::Denied => self.service_case(kind, "Denied", 0),
            DecisionIssue::RateLimited(advice) => {
                let k = self.service_case_kind(kind, "RateLimited")?;
                let p = self.import_retry(k, &advice)?;
                self.service_case(kind, "RateLimited", p)
            }
            DecisionIssue::QuotaExhausted => self.service_case(kind, "QuotaExhausted", 0),
            DecisionIssue::Unavailable => self.service_case(kind, "Unavailable", 0),
            DecisionIssue::DeadlineExceeded(c) => {
                let k = self.service_case_kind(kind, "DeadlineExceeded")?;
                let p = self.import_commitment(k, &c)?;
                self.service_case(kind, "DeadlineExceeded", p)
            }
            DecisionIssue::Cancelled(c) => {
                let k = self.service_case_kind(kind, "Cancelled")?;
                let p = self.import_commitment(k, &c)?;
                self.service_case(kind, "Cancelled", p)
            }
            DecisionIssue::InvalidResponse => self.service_case(kind, "InvalidResponse", 0),
            DecisionIssue::Other(d) => self.service_other(kind, &d),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::image_header;

    #[test]
    fn image_headers_give_format_and_size() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&640u32.to_be_bytes());
        png.extend_from_slice(&480u32.to_be_bytes());
        assert_eq!(image_header(&png), Ok((0, 640, 480)));
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&[0x20, 0x03, 0x58, 0x02]);
        assert_eq!(image_header(&gif), Ok((2, 800, 600)));
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01,
            0xE0, 0x02, 0x80,
        ];
        assert_eq!(image_header(&jpeg), Ok((1, 640, 480)));
        assert_eq!(image_header(b"not an image"), Err("UnsupportedFormat"));
        assert_eq!(image_header(b"\x89PNG\r\n\x1a\n"), Err("Damaged"));
        assert_eq!(image_header(b""), Err("Damaged"));
    }
}
