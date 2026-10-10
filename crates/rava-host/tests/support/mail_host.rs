//! Explicit synthetic authority for local mail qualification and native embedding.
use rava_host::{
    Grant, Host, Kind, Persistence, Request,
    providers::{CredentialIssue, CredentialResolver, Secret},
    transport::{ResolveFuture, Resolver, TransportPolicy},
};
use rava_services::provider::{AdapterBinding, ProviderRequest};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
pub struct Credentials {
    pub calls: AtomicUsize,
    pub value: Option<String>,
}
impl CredentialResolver for Credentials {
    fn resolve(&self, name: &str) -> Result<Option<Secret>, CredentialIssue> {
        assert_eq!(name, "RAVA_SYNTHETIC_MAIL");
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(self.value.clone().map(Secret::new))
    }
}
pub struct LocalDns;
impl Resolver for LocalDns {
    fn resolve(&self, host: String, port: u16, _: usize) -> ResolveFuture {
        Box::pin(async move {
            if host != "provider.test" {
                return Err(());
            }
            Ok(vec![SocketAddr::new(IpAddr::from([127, 0, 0, 1]), port)])
        })
    }
}
#[derive(Clone)]
pub struct Setup {
    pub adapter: String,
    pub port: u16,
    pub security: String,
    pub auth: String,
    pub credential: Option<String>,
    pub trust: bool,
    pub private: bool,
    pub maximum: usize,
    pub header_limit: usize,
    pub timeout: Duration,
    pub allowed: Option<Vec<String>>,
}
impl Setup {
    pub fn smtp(port: u16, security: &str, auth: &str) -> Self {
        Self {
            adapter: "smtp-mail".into(),
            port,
            security: security.into(),
            auth: auth.into(),
            credential: Some("synthetic-mail-key".into()),
            trust: true,
            private: true,
            maximum: 2_000_000,
            header_limit: 32768,
            timeout: Duration::from_secs(3),
            allowed: None,
        }
    }
    pub fn resend(port: u16) -> Self {
        Self {
            adapter: "resend-mail".into(),
            ..Self::smtp(port, "tls", "plain")
        }
    }
    pub fn host(&self) -> (Host, Grant, Arc<Credentials>) {
        let mut h = Host::real();
        let c = Arc::new(Credentials {
            calls: AtomicUsize::new(0),
            value: self.credential.clone(),
        });
        h.set_credential_resolver(c.clone()).unwrap();
        h.set_transport_policy(TransportPolicy {
            resolver: Arc::new(LocalDns),
            private_addresses: if self.private {
                [IpAddr::from([127, 0, 0, 1])].into_iter().collect()
            } else {
                Default::default()
            },
            additional_roots: if self.trust {
                vec![include_bytes!("../tls/ca.pem").to_vec()]
            } else {
                vec![]
            },
            maximum_header_bytes: self.header_limit,
            ..Default::default()
        })
        .unwrap();
        let smtp = self.adapter == "smtp-mail";
        let mut cfg = serde_json::json!({"sender":"sender@example.test"});
        if smtp {
            cfg["security"] = serde_json::json!(self.security);
            cfg["authentication"] = serde_json::json!(self.auth);
            cfg["username"] = serde_json::json!(if self.auth == "none" {
                ""
            } else {
                "user@example.test"
            });
            cfg["ehlo_name"] = serde_json::json!("client.example.test");
        }
        if let Some(allowed) = &self.allowed {
            cfg["allowed_recipients"] = serde_json::json!(allowed);
        }
        let provider = ProviderRequest {
            operations: vec!["send".into()],
            origins: vec![format!(
                "{}://provider.test:{}",
                if !smtp {
                    "https"
                } else if self.security == "tls" {
                    "smtps"
                } else {
                    "smtp"
                },
                self.port
            )],
            credential_env: "RAVA_SYNTHETIC_MAIL".into(),
            maximum_bytes: self.maximum,
            timeout_nanoseconds: self.timeout.as_nanos().try_into().unwrap(),
            adapter: Some(AdapterBinding {
                name: "mail".into(),
                implementation: self.adapter.clone(),
                version: "1.0.0".into(),
                config: Some(cfg),
            }),
        };
        let g = h
            .grant(Request {
                file_policy: None,
                name: "mail".into(),
                kind: Kind::ProviderGrant,
                root: None,
                maximum: self.maximum,
                persistence: Persistence::Written,
                provider: Some(provider),
            })
            .unwrap();
        (h, g, c)
    }
}
