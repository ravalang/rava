//! Opaque provider values retain the original launch capability and host token.
use super::*;
impl Runtime {
    pub(super) fn provider_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        use rava_host::providers::InitializationIssue;
        use rava_host::providers::ServiceKind;
        let (value, kind) = args[0];
        let service = match code {
            101 => ServiceKind::Speech,
            102 => ServiceKind::Text,
            103 => ServiceKind::Mail,
            _ => return Err(RuntimeError::InvalidKind),
        };
        let result = match self.grant_value(value, kind, rava_host::Kind::ProviderGrant) {
            Ok(grant) => self.host.configure_provider(grant, service),
            Err(_) => Err(InitializationIssue::Denied),
        };
        match result {
            Ok(token) => {
                self.revised_charge(0, 64)?;
                let handle = self.build_record(self.payload_kind(out, 0)?, &[value])?;
                self.revised_charge(0, 64)?;
                self.charged_bytes += 64;
                self.provider_handles.insert(handle, (value, token));
                self.tagged(out, 0, handle)
            }
            Err(issue) => self.failed(
                out,
                match issue {
                    InitializationIssue::AdapterUnavailable => "AdapterUnavailable",
                    InitializationIssue::MissingCredential => "MissingCredential",
                    InitializationIssue::IncompatibleVersion => "IncompatibleVersion",
                    InitializationIssue::InvalidConfiguration => "InvalidConfiguration",
                    InitializationIssue::Denied => "Denied",
                    InitializationIssue::UnsupportedFeature => "UnsupportedFeature",
                },
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_host::{
        Host,
        providers::{CredentialIssue, CredentialResolver, Secret},
    };
    use std::sync::Arc;
    const B: u32 = RECORD_KIND_BASE;
    const V: u32 = VARIANT_KIND_BASE;
    struct FixtureCredential;
    impl CredentialResolver for FixtureCredential {
        fn resolve(&self, _: &str) -> Result<Option<Secret>, CredentialIssue> {
            Ok(Some(Secret::new("fixture-token".into())))
        }
    }
    fn record(r: &mut Runtime, k: u32, name: &str, fields: &[(&str, u32)]) {
        r.schema_begin(k, fields.len()).unwrap();
        for c in name.chars() {
            r.schema_name(k, None, c as u32).unwrap();
        }
        for (i, (name, t)) in fields.iter().enumerate() {
            r.schema_field(k, i, *t).unwrap();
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
        for (i, (name, t)) in cases.iter().enumerate() {
            r.variant_schema_case(k, i, *t).unwrap();
            for c in name.chars() {
                r.variant_schema_name(k, Some(i), c as u32).unwrap();
            }
        }
        r.type_role(k, role).unwrap();
        for c in label.chars() {
            r.type_label(k, c as u32).unwrap();
        }
    }
    fn setup() -> (Runtime, u64, rava_host::providers::ProviderRevoker) {
        let mut r = Runtime::default();
        record(&mut r, B, "ProviderGrant", &[("_storage", 0)]);
        record(&mut r, B + 1, "TextProvider", &[("_grant", B)]);
        variant(
            &mut r,
            V,
            "InitializationIssue",
            &[
                ("AdapterUnavailable", NO_PAYLOAD),
                ("MissingCredential", NO_PAYLOAD),
                ("IncompatibleVersion", NO_PAYLOAD),
                ("InvalidConfiguration", NO_PAYLOAD),
                ("Denied", NO_PAYLOAD),
                ("UnsupportedFeature", NO_PAYLOAD),
            ],
            35,
        );
        variant(
            &mut r,
            V + 1,
            "Outcome of (TextProvider) because (InitializationIssue)",
            &[("Perfect", B + 1), ("Imperfect", V)],
            2,
        );
        r.seal_schemas().unwrap();
        let json = fixture_manifest();
        let provider = rava_host::selections(
            &json,
            std::path::Path::new("."),
            &["using=service".into()],
            &[("using".into(), "ProviderGrant".into())],
        )
        .unwrap()
        .remove(0);
        let mut host = Host::memory();
        host.set_credential_resolver(Arc::new(FixtureCredential))
            .unwrap();
        let g = host.grant(provider).unwrap();
        let revoker = host.provider_revoker(g).unwrap();
        r.install_host(host, vec![g]).unwrap();
        let grant = r.grant_arguments(&[("using".into(), B)]).unwrap()[0];
        r.enter().unwrap();
        (r, grant, revoker)
    }
    fn fixture_manifest() -> String {
        "[project]\nname='provider-runtime'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants.service]\nkind='provider'\noperations=['summarize']\nendpoints=['https://example.invalid']\ncredential_env='FIXTURE_KEY'\nmaximum_bytes=1024\ntimeout_nanoseconds=1000000000\n[adapters.local]\nimplementation='openai-text'\nversion='1.0.0'\ngrant='service'\n[adapters.local.config]\nmodel='fixture'\nlanguage='pt'\nmaximum_output_tokens=16\nsummary_policy='complete'\n".into()
    }
    #[test]
    fn provider_lifetime_retains_grant_and_reclaims_tokens() {
        let (mut r, grant, _) = setup();
        let baseline = r.charged_bytes();
        for _ in 0..256 {
            r.enter().unwrap();
            let result = r.collection(102, &[(grant, B)], V + 1).unwrap();
            let provider = r.variant_payload(result, V + 1, 0, B + 1).unwrap();
            let provider = r.leave(provider, B + 1).unwrap();
            assert_eq!(r.provider_handles[&provider].0, grant);
            assert_eq!(r.rf(provider, B + 1, 0).unwrap(), grant);
            assert!(
                r.host
                    .validate_provider(r.provider_handles[&provider].1)
                    .is_ok()
            );
            r.enter().unwrap();
            r.tail_begin().unwrap();
            r.tail_keep(provider).unwrap();
            r.tail_exit().unwrap();
            r.enter().unwrap();
            r.leave(0, 2).unwrap();
            r.renew(grant, B).unwrap();
            assert!(r.provider_handles.is_empty());
            assert_eq!(r.charged_bytes(), baseline);
        }
    }
    #[test]
    fn provider_result_allocation_failure_rolls_back() {
        let (mut r, grant, _) = setup();
        let baseline = r.charged_bytes();
        let initial = r.live_values();
        let budget = r.heap_budget;
        for extra in [0, 32, 64, 128, 256] {
            r.heap_budget = baseline + extra;
            if r.collection(102, &[(grant, B)], V + 1).is_ok() {
                r.renew(grant, B).unwrap();
            }
            assert_eq!(r.charged_bytes(), baseline);
            assert_eq!(r.live_values(), initial);
            assert!(r.provider_handles.is_empty());
        }
        r.heap_budget = budget;
        assert!(r.collection(102, &[(grant, B)], V + 1).is_ok());
    }
    #[test]
    fn provider_source_storage_and_malformed_abi_are_rejected() {
        let (mut r, grant, revoker) = setup();
        assert!(r.start_record(B).is_err());
        assert!(r.start_record(B + 1).is_err());
        assert!(r.project_record(grant, B, 0, 0).is_err());
        for code in [101, 103, 104] {
            assert!(r.collection(code, &[(grant, B)], V + 1).is_err());
        }
        assert!(r.collection(102, &[], V + 1).is_err());
        assert!(r.collection(102, &[(grant, B)], B + 1).is_err());
        let result = r.collection(102, &[(grant, B)], V + 1).unwrap();
        let provider = r.variant_payload(result, V + 1, 0, B + 1).unwrap();
        assert!(r.project_record(provider, B + 1, 0, B).is_err());
        assert!(r.record_equal(provider, provider).is_err());
        revoker.revoke();
        let result = r.collection(102, &[(grant, B)], V + 1).unwrap();
        assert!(r.is_variant_case(result, V + 1, 1).unwrap());
        let reason = r.variant_payload(result, V + 1, 1, V).unwrap();
        assert!(r.is_variant_case(reason, V, 4).unwrap());
    }
}
