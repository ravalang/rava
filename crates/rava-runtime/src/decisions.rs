//! `Rava.Decisions` on both engines: questions and evidence read from Rava values, the host's
//! call through the provider grant, and the answers built back as Rava values; checked images.
use super::*;
use rava_services::intelligence::*;

impl Runtime {
    pub fn set_image_limits(&mut self, limits: ImageLimits) -> Result<(), RuntimeError> {
        if !self.frames.is_empty() {
            return Err(RuntimeError::Internal(
                crate::checks::Check::RuntimeAlreadyRunning,
            ));
        }
        self.image_limits = limits;
        Ok(())
    }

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
        let (bytes_value, _) = args[0];
        let bytes = self
            .byte_buffers
            .get(&bytes_value)
            .ok_or(RuntimeError::InvalidHandle)?
            .clone();
        let mut limits = self.image_limits;
        limits.working_bytes = limits.working_bytes.min(
            self.heap_budget
                .saturating_sub(self.charged_bytes)
                .saturating_sub(self.collection_temporary),
        );
        let checked = match rava_media::images::decode_image(bytes, &limits) {
            Ok(image) => image,
            Err(issue) => {
                return self.failed(
                    out,
                    match issue {
                        rava_media::images::ImageIssue::UnsupportedFormat => "UnsupportedFormat",
                        rava_media::images::ImageIssue::Damaged => "Damaged",
                        rava_media::images::ImageIssue::TooLarge => "TooLarge",
                    },
                );
            }
        };
        self.revised_charge(0, 256)?;
        let info = *checked.info();
        let image = self.payload_kind(out, 0)?;
        let format_kind = self.field_kind(image, 0)?;
        let format = self.new_variant(format_kind, info.format as usize, 0, NO_PAYLOAD)?;
        let width = self.natural(self.field_kind(image, 1)?, info.width as usize)?;
        let height = self.natural(self.field_kind(image, 2)?, info.height as usize)?;
        let value = self.build_record(image, &[format, width, height, bytes_value])?;
        self.revised_charge(0, 256)?;
        self.charged_bytes += 256;
        self.image_values.insert(value, checked);
        self.tagged(out, 0, value)
    }

    /// The checked carrier and its Rava graph edge must still own the same bytes.
    pub(super) fn decision_image(
        &self,
        value: u64,
        kind: u32,
    ) -> Result<DecisionImage, RuntimeError> {
        let checked = self
            .image_values
            .get(&value)
            .ok_or(RuntimeError::InvalidHandle)?;
        let bytes = self.rf(value, kind, 3)?;
        if !std::sync::Arc::ptr_eq(
            checked.encoded(),
            self.byte_buffers
                .get(&bytes)
                .ok_or(RuntimeError::InvalidHandle)?,
        ) {
            return Err(RuntimeError::InvalidHandle);
        }
        Ok(checked.clone())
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
        let length = self.get_string(value)?.len();
        self.temporary(length, 1)?;
        Ok(self.get_string(value)?.to_owned())
    }
    fn pairs(&mut self, list: u64, kind: u32) -> Result<Vec<(String, String)>, RuntimeError> {
        let element = self.list_shape(kind)?.1;
        let values = self.list_values(list, kind)?;
        let mut out = self.vector(values.len())?;
        for item in values {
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
        let question_values = self.list_values(questions_value, questions_kind)?;
        let mut questions = self.vector(question_values.len())?;
        for item in question_values {
            questions.push(self.decision_question(item, question_kind)?);
        }
        let item_kind = self.list_shape(evidence_kind)?.1;
        let evidence_values = self.list_values(evidence_value, evidence_kind)?;
        let mut evidence = self.vector(evidence_values.len())?;
        for item in evidence_values {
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
mod image_tests {
    use super::*;
    const BYTES: u32 = RECORD_KIND_BASE;
    const NAT: u32 = RECORD_KIND_BASE + 1;
    const IMAGE: u32 = RECORD_KIND_BASE + 2;
    const FORMAT: u32 = VARIANT_KIND_BASE;
    const ISSUE: u32 = VARIANT_KIND_BASE + 1;
    const OUTCOME: u32 = VARIANT_KIND_BASE + 2;
    const PNG: &[u8] = include_bytes!("../../rava-media/tests/fixtures/images/square.png");
    fn setup() -> Runtime {
        let mut r = Runtime::default();
        for (kind, name, fields) in [
            (BYTES, "Bytes", vec![("_storage", 2)]),
            (NAT, "Nat", vec![("value", 0)]),
            (
                IMAGE,
                "Rava.Decisions.Image",
                vec![
                    ("format", FORMAT),
                    ("width", NAT),
                    ("height", NAT),
                    ("bytes", BYTES),
                ],
            ),
        ] {
            r.schema_begin(kind, fields.len()).unwrap();
            for c in name.chars() {
                r.schema_name(kind, None, c as u32).unwrap();
            }
            for (i, (field, ty)) in fields.iter().enumerate() {
                r.schema_field(kind, i, *ty).unwrap();
                for c in field.chars() {
                    r.schema_name(kind, Some(i), c as u32).unwrap();
                }
            }
            r.type_role(
                kind,
                if kind == BYTES {
                    33
                } else if kind == NAT {
                    6
                } else {
                    0
                },
            )
            .unwrap();
            for c in name.chars() {
                r.type_label(kind, c as u32).unwrap();
            }
        }
        for (kind, name, role, cases) in [
            (
                FORMAT,
                "Rava.Decisions.ImageFormat",
                0,
                vec![
                    ("Png", NO_PAYLOAD),
                    ("Jpeg", NO_PAYLOAD),
                    ("Gif", NO_PAYLOAD),
                    ("Webp", NO_PAYLOAD),
                ],
            ),
            (
                ISSUE,
                "Rava.Decisions.ImageIssue",
                0,
                vec![
                    ("UnsupportedFormat", NO_PAYLOAD),
                    ("Damaged", NO_PAYLOAD),
                    ("TooLarge", NO_PAYLOAD),
                ],
            ),
            (
                OUTCOME,
                "Outcome of (Rava.Decisions.Image) because (Rava.Decisions.ImageIssue)",
                2,
                vec![("Perfect", IMAGE), ("Imperfect", ISSUE)],
            ),
        ] {
            r.variant_schema_begin(kind, cases.len()).unwrap();
            for c in name.split_whitespace().next().unwrap().chars() {
                r.variant_schema_name(kind, None, c as u32).unwrap();
            }
            for (i, (case, ty)) in cases.iter().enumerate() {
                r.variant_schema_case(kind, i, *ty).unwrap();
                for c in case.chars() {
                    r.variant_schema_name(kind, Some(i), c as u32).unwrap();
                }
            }
            r.type_role(kind, role).unwrap();
            for c in name.chars() {
                r.type_label(kind, c as u32).unwrap();
            }
        }
        for (kind, name, symbol_kind) in [
            (IMAGE, "Image", rava_source::identity::SymbolKind::Record),
            (
                FORMAT,
                "ImageFormat",
                rava_source::identity::SymbolKind::Variant,
            ),
            (
                ISSUE,
                "ImageIssue",
                rava_source::identity::SymbolKind::Variant,
            ),
        ] {
            let declaration = rava_source::identity::SymbolKey {
                module: rava_source::identity::ModuleIdentity::Standard {
                    bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                    domain: "Rava.Decisions".into(),
                },
                kind: symbol_kind,
                name: vec![name.into()],
            };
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
                rava_source::identity::InlineType::Named {
                    declaration,
                    arguments: vec![],
                    opaque: false,
                },
                None,
            )
            .unwrap();
        }
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        r
    }
    #[test]
    fn checked_images_share_bytes_survive_transfer_and_release_their_charge() {
        let mut r = setup();
        let bytes = r.wrapped_bytes(BYTES, PNG).unwrap();
        let result = r.decode_image(&[(bytes, BYTES)], OUTCOME).unwrap();
        let image = r.variant_payload(result, OUTCOME, 0, IMAGE).unwrap();
        assert_eq!(r.rf(image, IMAGE, 3).unwrap(), bytes);
        let checked = r.decision_image(image, IMAGE).unwrap();
        assert!(std::sync::Arc::ptr_eq(
            checked.encoded(),
            &r.byte_buffers[&bytes]
        ));
        let snapshot = r.snapshot(&[(image, IMAGE)], usize::MAX).unwrap();
        let mut child = setup();
        let imported = child.import_snapshot(&snapshot, image, IMAGE).unwrap();
        assert_eq!(child.decision_image(imported, IMAGE).unwrap(), checked);
        child.leave(0, 2).unwrap();
        assert!(child.image_values.is_empty());
        assert_eq!(child.charged_bytes(), 0);
        r.leave(0, 2).unwrap();
        assert!(r.image_values.is_empty());
        assert!(r.byte_buffers.is_empty());
        assert_eq!(r.charged_bytes(), 0);
    }
    #[test]
    fn image_bytes_cannot_be_substituted_after_validation() {
        let mut r = setup();
        let bytes = r.wrapped_bytes(BYTES, PNG).unwrap();
        let result = r.decode_image(&[(bytes, BYTES)], OUTCOME).unwrap();
        let image = r.variant_payload(result, OUTCOME, 0, IMAGE).unwrap();
        let different = r.wrapped_bytes(BYTES, PNG).unwrap();
        let fields = [
            r.rf(image, IMAGE, 0).unwrap(),
            r.rf(image, IMAGE, 1).unwrap(),
            r.rf(image, IMAGE, 2).unwrap(),
            different,
        ];
        let forged = r.build_record(IMAGE, &fields).unwrap();
        assert!(r.decision_image(forged, IMAGE).is_err());
        r.image_values
            .insert(forged, r.image_values[&image].clone());
        assert!(r.decision_image(forged, IMAGE).is_err());
    }
}
