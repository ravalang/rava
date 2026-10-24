//! Checked email values and transactional publication of delivery observations.
use super::*;
use rava_services::{
    contracts::*,
    mail::{self, Attachment, Email, MailError},
};
impl Runtime {
    fn mail_limits(&self) -> ServiceLimits {
        let mut limits = self.service_limits;
        limits.scratch_bytes = limits.scratch_bytes.min(
            self.heap_budget
                .saturating_sub(self.charged_bytes)
                .saturating_sub(self.collection_temporary),
        );
        limits
    }
    fn mail_attachment(&mut self, value: u64, kind: u32) -> Result<Attachment, RuntimeError> {
        let name = self.rf(value, kind, 0)?;
        let bytes = self.rf(value, kind, 1)?;
        let ty = self.rf(value, kind, 2)?;
        let n = self
            .get_string(name)?
            .len()
            .saturating_add(self.get_string(ty)?.len());
        self.temporary(n, 1)?;
        let a = Attachment {
            name: self.get_string(name)?.into(),
            media_type: self.get_string(ty)?.into(),
            bytes: self
                .byte_buffers
                .get(&bytes)
                .ok_or(RuntimeError::InvalidHandle)?
                .clone(),
        };
        mail::attachment(&a.name, &a.media_type).map_err(|_| RuntimeError::InvalidKind)?;
        Ok(a)
    }
    fn email_fields(&mut self, fields: &[(u64, u32)]) -> Result<Email, RuntimeError> {
        let length = self.get_string(fields[0].0)?.len();
        self.temporary(length, 1)?;
        let subject = self.get_string(fields[0].0)?.to_owned();
        let body = self.text_projection(fields[1].0, fields[1].1)?;
        self.temporary(body.len(), 1)?;
        let (option, kind) = fields[2];
        let tag = self.variant(option, kind)?.case;
        let html = match tag {
            0 => {
                let hk = self.payload_kind(kind, 0)?;
                let h = self.variant_payload(option, kind, 0, hk)?;
                let data = self.markup_root(h, hk)?;
                let nodes = rava_format::markup::html::from_data(&data)
                    .map_err(|_| RuntimeError::InvalidKind)?;
                let s = rava_format::markup::html::render(&nodes)
                    .map_err(|_| RuntimeError::InvalidKind)?;
                self.temporary(s.len(), 1)?;
                Some(s)
            }
            1 => None,
            _ => return Err(RuntimeError::InvalidKind),
        };
        let (list, kind) = fields[3];
        let items = self.list_values(list, kind)?;
        if items.len() > self.service_limits.units {
            return Err(RuntimeError::budget(
                "mail attachments",
                self.service_limits.units as u64,
                Some(items.len() as u64),
            ));
        }
        let element = self.list_shape(kind)?.1;
        let mut attachments = self.vector(items.len())?;
        for value in items {
            attachments.push(self.mail_attachment(value, element)?);
        }
        Ok(Email {
            subject,
            body,
            html,
            attachments,
        })
    }
    fn email_value(&mut self, value: u64, kind: u32) -> Result<Email, RuntimeError> {
        let fields = (0..4)
            .map(|i| Ok((self.rf(value, kind, i)?, self.field_kind(kind, i)?)))
            .collect::<Result<Vec<_>, RuntimeError>>()?;
        self.email_fields(&fields)
    }
    fn mail_issue_result(&mut self, out: u32, error: MailError) -> Result<u64, RuntimeError> {
        let issue = self.import_mail_issue(self.payload_kind(out, 1)?, error)?;
        self.tagged(out, 1, issue)
    }
    pub(super) fn mail_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        match code {
            106 => match mail::recipient(self.get_string(args[0].0)?) {
                Ok(address) => {
                    let value = self.wrapped_string(self.payload_kind(out, 0)?, address)?;
                    self.tagged(out, 0, value)
                }
                Err(e) => self.mail_issue_result(out, e),
            },
            107 => {
                let address = self.rf(args[0].0, args[0].1, 0)?;
                let s = self.get_string(address)?;
                if !mail::recipient(s).is_ok_and(|n| n == s) {
                    return Err(RuntimeError::InvalidKind);
                }
                Ok(address)
            }
            108 => {
                let name = self.get_string(args[0].0)?;
                let ty = self.get_string(args[2].0)?;
                let result = mail::attachment(name, ty).and_then(|()| {
                    let len = self
                        .byte_buffers
                        .get(&args[1].0)
                        .ok_or(MailIssue::InvalidDocument)?
                        .len();
                    if name.len().saturating_add(ty.len()) > self.service_limits.output_bytes
                        || len > self.service_limits.request_bytes
                    {
                        Err(mail::other("mail_document_limit"))
                    } else {
                        Ok(())
                    }
                });
                match result {
                    Ok(()) => {
                        let kind = self.payload_kind(out, 0)?;
                        let value = self.build_record(kind, &[args[0].0, args[1].0, args[2].0])?;
                        self.tagged(out, 0, value)
                    }
                    Err(e) => self.mail_issue_result(out, e),
                }
            }
            109 => {
                let email = self.email_fields(args)?;
                match mail::validate(&email, self.mail_limits()) {
                    Ok(()) => {
                        let kind = self.payload_kind(out, 0)?;
                        let value =
                            self.build_record(kind, &args.iter().map(|v| v.0).collect::<Vec<_>>())?;
                        self.tagged(out, 0, value)
                    }
                    Err(e) => self.mail_issue_result(out, e),
                }
            }
            110..=113 => {
                let email = self.email_value(args[0].0, args[0].1)?;
                mail::validate(&email, self.mail_limits())
                    .map_err(|_| RuntimeError::InvalidKind)?;
                self.rf(args[0].0, args[0].1, (code - 110) as usize)
            }
            114 => {
                if !mail::valid_key(self.get_string(args[0].0)?) {
                    return self.mail_issue_result(out, MailIssue::InvalidDocument);
                }
                let kind = self.payload_kind(out, 0)?;
                let value = self.build_record(kind, &[args[0].0])?;
                self.tagged(out, 0, value)
            }
            115 | 116 => {
                let (provider, kind) = args[args.len() - 1];
                let (grant, token) = *self
                    .provider_handles
                    .get(&provider)
                    .ok_or(RuntimeError::InvalidHandle)?;
                if self.rf(provider, kind, 0)? != grant {
                    return Err(RuntimeError::InvalidHandle);
                }
                let element = self.list_shape(args[0].1)?.1;
                let values = self.list_values(args[0].0, args[0].1)?;
                if values.len() > self.service_limits.units {
                    return self.mail_issue_result(out, mail::other("mail_recipient_limit"));
                }
                let mut recipients = self.vector(values.len())?;
                for v in values {
                    let a = self.rf(v, element, 0)?;
                    let length = self.get_string(a)?.len();
                    self.temporary(length, 1)?;
                    let s = self.get_string(a)?;
                    if !mail::recipient(s).is_ok_and(|n| n == s) {
                        return Err(RuntimeError::InvalidKind);
                    }
                    recipients.push(s.to_owned());
                }
                let key = if code == 116 {
                    let h = self.rf(args[2].0, args[2].1, 0)?;
                    let k = self.get_string(h)?;
                    if !mail::valid_key(k) {
                        return Err(RuntimeError::InvalidKind);
                    }
                    Some(k.to_owned())
                } else {
                    None
                };
                let email = self.email_value(args[1].0, args[1].1)?;
                self.task_external_started();
                let result = self.host.send_message(
                    token,
                    &recipients,
                    &email,
                    key.as_deref(),
                    self.mail_limits(),
                    self.task_cancellation(),
                );
                match result {
                    Ok(report) => {
                        let report = self.import_delivery(self.payload_kind(out, 0)?, &report)?;
                        self.tagged(out, 0, report)
                    }
                    Err(e) => self.mail_issue_result(out, e),
                }
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    fn import_delivery(&mut self, kind: u32, report: &DeliveryReport) -> Result<u64, RuntimeError> {
        let identity =
            self.service_optional_string(self.field_kind(kind, 0)?, report.identity.as_deref())?;
        let list = self.field_kind(kind, 1)?;
        let element = self.list_shape(list)?.1;
        let mut rows = self.vector(report.recipients.len())?;
        for r in &report.recipients {
            let address = self.allocate_string(r.recipient.clone())?;
            let state = self.service_case(
                self.field_kind(element, 1)?,
                match r.state {
                    MailObservation::Accepted => "Accepted",
                    MailObservation::Delivered => "Delivered",
                    MailObservation::Rejected => "Rejected",
                    MailObservation::Unknown => "Unknown",
                },
                0,
            )?;
            let scope = self.service_case(
                self.field_kind(element, 2)?,
                match r.scope {
                    MailScope::Submission => "Submission",
                    MailScope::RecipientServer => "RecipientServer",
                },
                0,
            )?;
            let receipt =
                self.service_optional_string(self.field_kind(element, 3)?, r.receipt.as_deref())?;
            rows.push(self.build_record(element, &[address, state, scope, receipt])?);
        }
        let recipients = self.build_list(list, &rows)?;
        let commitment = self.import_commitment(self.field_kind(kind, 2)?, &report.commitment)?;
        let provenance = self.import_provenance(self.field_kind(kind, 3)?, &report.provenance)?;
        self.build_record(kind, &[identity, recipients, commitment, provenance])
    }
    fn import_mail_issue(&mut self, kind: u32, error: MailError) -> Result<u64, RuntimeError> {
        use MailIssue::*;
        match error {
            InvalidRecipient => self.service_case(kind, "InvalidRecipient", 0),
            InvalidDocument => self.service_case(kind, "InvalidDocument", 0),
            InvalidCredential => self.service_case(kind, "InvalidCredential", 0),
            Denied => self.service_case(kind, "Denied", 0),
            Unavailable => self.service_case(kind, "Unavailable", 0),
            InvalidResponse => self.service_case(kind, "InvalidResponse", 0),
            UnsupportedFeature => self.service_case(kind, "UnsupportedFeature", 0),
            IdempotencyConflict => self.service_case(kind, "IdempotencyConflict", 0),
            QuotaExhausted => self.service_case(kind, "QuotaExhausted", 0),
            RateLimited(value) => {
                let k = self.service_case_kind(kind, "RateLimited")?;
                let v = self.import_retry(k, &value)?;
                self.service_case(kind, "RateLimited", v)
            }
            DeadlineExceeded(value) => {
                let k = self.service_case_kind(kind, "DeadlineExceeded")?;
                let v = self.import_commitment(k, &value)?;
                self.service_case(kind, "DeadlineExceeded", v)
            }
            Cancelled(value) => {
                let k = self.service_case_kind(kind, "Cancelled")?;
                let v = self.import_commitment(k, &value)?;
                self.service_case(kind, "Cancelled", v)
            }
            Incomplete(value) => {
                let k = self.service_case_kind(kind, "Incomplete")?;
                let report = self.import_delivery(self.field_kind(k, 0)?, &value.report)?;
                let reason = self.import_termination(self.field_kind(k, 1)?, &value.reason)?;
                let commitment =
                    self.import_commitment(self.field_kind(k, 2)?, &value.commitment)?;
                let v = self.build_record(k, &[report, reason, commitment])?;
                self.service_case(kind, "Incomplete", v)
            }
            Other(value) => self.service_other(kind, &value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const B: u32 = RECORD_KIND_BASE;
    const V: u32 = VARIANT_KIND_BASE;
    fn record(r: &mut Runtime, k: u32, name: &str, fields: &[(&str, u32)], role: u32) {
        r.schema_begin(k, fields.len()).unwrap();
        for c in name.chars() {
            r.schema_name(k, None, c as u32).unwrap();
        }
        r.type_role(k, role).unwrap();
        for c in name.chars() {
            r.type_label(k, c as u32).unwrap();
        }
        for (i, (n, t)) in fields.iter().enumerate() {
            r.schema_field(k, i, *t).unwrap();
            for c in n.chars() {
                r.schema_name(k, Some(i), c as u32).unwrap();
            }
        }
    }
    fn variant(r: &mut Runtime, k: u32, label: &str, cases: &[(&str, u32)], role: u32) {
        r.variant_schema_begin(k, cases.len()).unwrap();
        for c in format!("FixtureVariant{k}").chars() {
            r.variant_schema_name(k, None, c as u32).unwrap();
        }
        r.type_role(k, role).unwrap();
        for c in label.chars() {
            r.type_label(k, c as u32).unwrap();
        }
        for (i, (n, t)) in cases.iter().enumerate() {
            r.variant_schema_case(k, i, *t).unwrap();
            for c in n.chars() {
                r.variant_schema_name(k, Some(i), c as u32).unwrap();
            }
        }
    }
    fn runtime() -> Runtime {
        let mut r = Runtime::default();
        variant(
            &mut r,
            V,
            "Option of (String)",
            &[("Present", 4), ("Absent", NO_PAYLOAD)],
            1,
        );
        variant(
            &mut r,
            V + 1,
            "List of (String)",
            &[("Empty", NO_PAYLOAD), ("Cons", B)],
            4,
        );
        record(&mut r, B, "Link", &[("left", 4), ("right", V + 1)], 3);
        record(
            &mut r,
            B + 1,
            "ServiceProvenance",
            &[
                ("adapter", 4),
                ("adapter_version", 4),
                ("provider", 4),
                ("requested_model", 4),
                ("reported_model", V),
                ("request_identity", V),
                ("configuration_fingerprint", 4),
                ("input_identity", 4),
                ("requested_features", V + 1),
                ("transformations", V + 1),
            ],
            34,
        );
        record(
            &mut r,
            B + 2,
            "RecipientReport",
            &[
                ("recipient", 4),
                ("state", V + 3),
                ("scope", V + 4),
                ("receipt", V),
            ],
            34,
        );
        record(
            &mut r,
            B + 3,
            "DeliveryReport",
            &[
                ("identity", V),
                ("recipients", V + 5),
                ("commitment", V + 2),
                ("provenance", B + 1),
            ],
            34,
        );
        record(&mut r, B + 4, "ServiceReceipt", &[("identity", 4)], 34);
        variant(
            &mut r,
            V + 2,
            "CommitState",
            &[
                ("NotSubmitted", NO_PAYLOAD),
                ("Rejected", NO_PAYLOAD),
                ("Acknowledged", B + 4),
                ("Unknown", NO_PAYLOAD),
            ],
            35,
        );
        variant(
            &mut r,
            V + 3,
            "MailObservation",
            &[
                ("Accepted", NO_PAYLOAD),
                ("Delivered", NO_PAYLOAD),
                ("Rejected", NO_PAYLOAD),
                ("Unknown", NO_PAYLOAD),
            ],
            35,
        );
        variant(
            &mut r,
            V + 4,
            "MailScope",
            &[("Submission", NO_PAYLOAD), ("RecipientServer", NO_PAYLOAD)],
            35,
        );
        variant(
            &mut r,
            V + 5,
            "List of (RecipientReport)",
            &[("Empty", NO_PAYLOAD), ("Cons", B + 5)],
            4,
        );
        record(
            &mut r,
            B + 5,
            "LinkReport",
            &[("left", B + 2), ("right", V + 5)],
            3,
        );
        record(&mut r, B + 6, "Recipient", &[("_address", 4)], 33);
        record(&mut r, B + 7, "DeliveryKey", &[("_value", 4)], 33);
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        r
    }
    fn report() -> DeliveryReport {
        let mut report = DeliveryReport {
            identity: None,
            recipients: ["a@example.test", "b@example.test"]
                .into_iter()
                .map(|r| RecipientReport {
                    recipient: r.into(),
                    state: MailObservation::Unknown,
                    scope: MailScope::Submission,
                    receipt: None,
                })
                .collect(),
            commitment: CommitState::NotSubmitted,
            provenance: ServiceProvenance {
                adapter: "resend-mail".into(),
                adapter_version: "1.0.0".into(),
                provider: "resend".into(),
                requested_model: "mail-submission/v1".into(),
                reported_model: None,
                request_identity: None,
                configuration_fingerprint: "a".repeat(64),
                input_identity: "b".repeat(64),
                requested_features: vec!["submission".into()],
                transformations: vec!["plain-text-projection/v1".into()],
            },
        };
        mail::acknowledge(&mut report, "service-id");
        report
    }
    #[test]
    fn delivery_allocation_failure_rolls_back_every_created_value() {
        let mut r = runtime();
        let keep = r.allocate_string("retained".into()).unwrap();
        let bytes = r.charged_bytes();
        let live = r.live_values();
        let budget = r.heap_budget;
        let mut success = 0;
        let mut failed = 0;
        for extra in [0, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384] {
            r.heap_budget = bytes + extra;
            match r.collection_transaction(|r| r.import_delivery(B + 3, &report())) {
                Ok(value) => {
                    r.validate_value(value, B + 3).unwrap();
                    success += 1;
                    r.renew(keep, 4).unwrap();
                }
                Err(_) => failed += 1,
            }
            assert_eq!(r.charged_bytes(), bytes);
            assert_eq!(r.live_values(), live);
            assert_eq!(r.get_string(keep).unwrap(), "retained");
        }
        assert!(success > 0 && failed > 4);
        r.heap_budget = budget;
    }
    #[test]
    fn delivery_reports_survive_nested_scope_and_release_temporaries() {
        let mut r = runtime();
        let baseline = r.charged_bytes();
        for _ in 0..128 {
            r.enter().unwrap();
            let v = r
                .collection_transaction(|r| r.import_delivery(B + 3, &report()))
                .unwrap();
            let v = r.leave(v, B + 3).unwrap();
            r.validate_value(v, B + 3).unwrap();
            r.renew(0, 2).unwrap();
            assert_eq!(r.charged_bytes(), baseline);
        }
    }
    #[test]
    fn opaque_mail_values_reject_raw_record_builders_and_forged_mailboxes() {
        let mut r = runtime();
        assert!(r.start_record(B + 6).is_err());
        assert!(r.start_record(B + 7).is_err());
        let bad = r
            .allocate_string("bad\r\nBcc:x@example.test".into())
            .unwrap();
        let value = r.build_record(B + 6, &[bad]).unwrap();
        assert!(r.collection(107, &[(value, B + 6)], 4).is_err());
        let good = r.allocate_string("a@example.test".into()).unwrap();
        let value = r.build_record(B + 6, &[good]).unwrap();
        assert_eq!(r.collection(107, &[(value, B + 6)], 4).unwrap(), good);
        assert!(r.collection(107, &[(value, B + 6)], 2).is_err());
    }
}
