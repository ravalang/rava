//! Deterministic authority used by the complete recording-to-delivery test application.
use rava_host::{
    Grant, Host, Kind, Persistence, Request,
    providers::{CredentialIssue, CredentialResolver, Secret},
    transport::{ResolveFuture, Resolver, TransportPolicy},
};
use rava_services::provider::{AdapterBinding, ProviderRequest};
use serde_json::{Value, json};
use std::{
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
struct Credentials {
    missing: String,
}
impl CredentialResolver for Credentials {
    fn resolve(&self, name: &str) -> Result<Option<Secret>, CredentialIssue> {
        if name == self.missing {
            return Ok(None);
        }
        if !["speech", "text", "mail"].contains(&name) {
            return Err(CredentialIssue::Unavailable);
        }
        Ok(Some(Secret::new(
            if name == "mail" {
                "synthetic-mail-key"
            } else {
                "synthetic-service-key"
            }
            .into(),
        )))
    }
}
struct Dns {
    pending_port: Option<u16>,
}
impl Resolver for Dns {
    fn resolve(&self, host: String, port: u16, _: usize) -> ResolveFuture {
        let pending = self.pending_port == Some(port);
        Box::pin(async move {
            if host != "provider.test" {
                return Err(());
            }
            // Hold this operation before submission until its unchanged grant
            // deadline expires. DNS/TLS scheduling cannot change request counts.
            if pending {
                std::future::pending::<()>().await;
            }
            Ok(vec![SocketAddr::new(IpAddr::from([127, 0, 0, 1]), port)])
        })
    }
}
pub fn configured(config: &Value) -> (Host, Vec<Grant>) {
    let root = Path::new(config["root"].as_str().unwrap());
    let mut h = Host::real();
    h.set_credential_resolver(Arc::new(Credentials {
        missing: config["missing"].as_str().unwrap_or("").into(),
    }))
    .unwrap();
    h.set_transport_policy(TransportPolicy {
        resolver: Arc::new(Dns {
            pending_port: config["deadline"].as_str().map(|stage| {
                let port = match stage {
                    "speech" => "speech_port",
                    "text" => "text_port",
                    _ => panic!("unknown deadline stage"),
                };
                u16::try_from(config[port].as_u64().unwrap()).unwrap()
            }),
        }),
        private_addresses: [IpAddr::from([127, 0, 0, 1])].into_iter().collect(),
        additional_roots: vec![include_bytes!("../../../rava-host/tests/tls/ca.pem").to_vec()],
        ..Default::default()
    })
    .unwrap();
    let file = |kind| Request {
        file_policy: None,
        name: if kind == Kind::FileRead {
            "reader"
        } else {
            "writer"
        }
        .into(),
        kind,
        root: Some(root.into()),
        maximum: if kind == Kind::FileWrite && config["small_output"] == true {
            1
        } else {
            2_000_000
        },
        persistence: Persistence::Durable,
        provider: None,
    };
    let service = |name: &str, port: &str| {
        let (implementation, mut c, scheme) = match name {
            "speech" => (
                "openai-speech",
                json!({"model":"whisper-1","language":"pt","timestamps":true,"diarization":false}),
                "https",
            ),
            "text" => (
                "openai-text",
                json!({"model":"fixture-model","language":"pt","maximum_output_tokens":256,"summary_policy":"complete"}),
                "https",
            ),
            "mail" if config["smtp"].is_string() => (
                "smtp-mail",
                json!({"sender":"sender@example.test","security":config["smtp"],"authentication":"plain","username":"user@example.test","ehlo_name":"client.example.test"}),
                if config["smtp"] == "tls" {
                    "smtps"
                } else {
                    "smtp"
                },
            ),
            "mail" => (
                "resend-mail",
                json!({"sender":"sender@example.test"}),
                "https",
            ),
            _ => unreachable!(),
        };
        if name == "mail" && config["deny_mail"] == true {
            c["allowed_recipients"] = json!([]);
        }
        let operation = match name {
            "speech" => "transcribe",
            "text" => "summarize",
            _ => "send",
        };
        let timeout = if config["deadline"] == name {
            150_000_000
        } else {
            3_000_000_000
        };
        Request {
            file_policy: None,
            name: name.into(),
            kind: Kind::ProviderGrant,
            root: None,
            maximum: 2_000_000,
            persistence: Persistence::Written,
            provider: Some(ProviderRequest {
                operations: vec![operation.into()],
                origins: vec![format!(
                    "{scheme}://provider.test:{}",
                    config[port].as_u64().unwrap()
                )],
                credential_env: name.into(),
                maximum_bytes: 2_000_000,
                timeout_nanoseconds: timeout,
                adapter: Some(AdapterBinding {
                    name: name.into(),
                    implementation: implementation.into(),
                    version: "1.0.0".into(),
                    config: Some(c),
                }),
            }),
        }
    };
    let requests = [
        file(Kind::FileRead),
        service("speech", "speech_port"),
        service("text", "text_port"),
        file(Kind::FileWrite),
        service("mail", "mail_port"),
    ];
    let grants: Vec<_> = requests.into_iter().map(|r| h.grant(r).unwrap()).collect();
    if config["initial_revocation"] == true {
        h.provider_revoker(grants[1]).unwrap().revoke();
    }
    if let Some(stage) = config["revoke"].as_str() {
        let index = match stage {
            "speech" => 1,
            "text" => 2,
            "mail" => 4,
            _ => panic!("unknown test stage"),
        };
        let revoke = h.provider_revoker(grants[index]).unwrap();
        let marker = root.join("revoke-now");
        std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(4);
            while Instant::now() < end {
                if marker.exists() {
                    revoke.revoke();
                    return;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
    }
    (h, grants)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::{Context, Poll, Waker};

    #[test]
    fn deadline_resolver_holds_only_the_selected_provider_before_submission() {
        let resolver = Dns {
            pending_port: Some(41001),
        };
        let mut context = Context::from_waker(Waker::noop());
        let mut held = resolver.resolve("provider.test".into(), 41001, 1);
        assert!(held.as_mut().poll(&mut context).is_pending());
        assert!(held.as_mut().poll(&mut context).is_pending());
        let mut other = resolver.resolve("provider.test".into(), 41002, 1);
        assert_eq!(
            other.as_mut().poll(&mut context),
            Poll::Ready(Ok(vec![SocketAddr::from(([127, 0, 0, 1], 41002))]))
        );
        let mut foreign = resolver.resolve("other.test".into(), 41001, 1);
        assert_eq!(foreign.as_mut().poll(&mut context), Poll::Ready(Err(())));
    }
}
