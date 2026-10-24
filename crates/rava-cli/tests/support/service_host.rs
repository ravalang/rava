//! Synthetic embedding and local TLS support for native/reference service qualification.
use rava_host::{
    Grant, Host, Kind, Persistence, Request,
    providers::{CredentialIssue, CredentialResolver, Secret, ServiceKind},
    transport::{ResolveFuture, Resolver, TransportPolicy},
};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::{IpAddr, SocketAddr, TcpListener},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub struct SyntheticCredentials;
impl CredentialResolver for SyntheticCredentials {
    fn resolve(&self, name: &str) -> Result<Option<Secret>, CredentialIssue> {
        assert_eq!(name, "RAVA_LOCAL_TEST_CREDENTIAL");
        Ok(Some(Secret::new("synthetic-service-key".into())))
    }
}
pub struct Loopback;
impl Resolver for Loopback {
    fn resolve(&self, host: String, port: u16, _: usize) -> ResolveFuture {
        Box::pin(async move {
            if host != "provider.test" {
                return Err(());
            }
            Ok(vec![SocketAddr::new(IpAddr::from([127, 0, 0, 1]), port)])
        })
    }
}
pub fn configured_host(
    speech_port: u16,
    text_port: u16,
    root: &Path,
    workflow: bool,
    policy: &str,
    maximum: usize,
    timeout: Duration,
) -> (Host, Vec<Grant>) {
    let mut host = Host::real();
    host.set_credential_resolver(Arc::new(SyntheticCredentials))
        .unwrap();
    let transport = TransportPolicy {
        resolver: Arc::new(Loopback),
        private_addresses: [IpAddr::from([127, 0, 0, 1])].into_iter().collect(),
        additional_roots: vec![include_bytes!("../../../rava-host/tests/tls/ca.pem").to_vec()],
        ..Default::default()
    };
    host.set_transport_policy(transport).unwrap();
    let provider = |name: &str, kind: ServiceKind, port: u16| {
        let (implementation, config) = match kind {
            ServiceKind::Speech => (
                "openai-speech",
                "model='whisper-1'\nlanguage='pt'\ntimestamps=true\ndiarization=false\n".to_owned(),
            ),
            ServiceKind::Text => (
                "openai-text",
                format!(
                    "model='fixture-model'\nlanguage='pt'\nmaximum_output_tokens=256\nsummary_policy='{policy}'\n"
                ),
            ),
            ServiceKind::Mail | ServiceKind::Decision => unreachable!(),
        };
        let manifest = format!(
            "[project]\nname='fixture'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants.service]\nkind='provider'\noperations=['{}']\nendpoints=['https://provider.test:{port}']\ncredential_env='RAVA_LOCAL_TEST_CREDENTIAL'\nmaximum_bytes={maximum}\ntimeout_nanoseconds={}\n[adapters.service]\nimplementation='{implementation}'\nversion='1.0.0'\ngrant='service'\n[adapters.service.config]\n{config}",
            kind.operation(),
            timeout.as_nanos()
        );
        let mut request = rava_host::selections(
            &manifest,
            root,
            &["using=service".into()],
            &[("using".into(), "ProviderGrant".into())],
        )
        .unwrap()
        .remove(0);
        request.name = name.into();
        request
    };
    let file = |kind: Kind| Request {
        file_policy: None,
        name: if kind == Kind::FileRead {
            "reader"
        } else {
            "writer"
        }
        .into(),
        kind,
        root: Some(root.to_path_buf()),
        maximum: 2_000_000,
        persistence: Persistence::Durable,
        provider: None,
    };
    let requests = if workflow {
        vec![
            file(Kind::FileRead),
            provider("speech", ServiceKind::Speech, speech_port),
            provider("text", ServiceKind::Text, text_port),
            file(Kind::FileWrite),
        ]
    } else if speech_port != 0 {
        vec![
            file(Kind::FileRead),
            provider("speech", ServiceKind::Speech, speech_port),
        ]
    } else {
        vec![provider("text", ServiceKind::Text, text_port)]
    };
    let grants = requests
        .into_iter()
        .map(|r| host.grant(r).unwrap())
        .collect();
    (host, grants)
}
pub fn configured_adapter_host(
    adapter: &str,
    port: u16,
    root: &Path,
    policy: &str,
    maximum: usize,
    timeout: Duration,
) -> (Host, Vec<Grant>) {
    use rava_services::provider::{AdapterBinding, ProviderRequest};
    let speech = adapter.ends_with("-speech");
    let decisions = adapter == "openai-decisions";
    let mut config = if speech {
        serde_json::json!({"model":"fixture-model","language":"pt","timestamps":true,"diarization":true})
    } else if decisions {
        serde_json::json!({"model":"fixture-model"})
    } else {
        serde_json::json!({"model":"fixture-model","language":"pt","maximum_output_tokens":256,"summary_policy":policy})
    };
    if adapter == "assemblyai-speech" {
        config["poll_interval_milliseconds"] = serde_json::json!(1);
    }
    if matches!(adapter, "xai-text" | "groq-text" | "deepseek-text") {
        config["output_mode"] = serde_json::json!(if adapter == "deepseek-text" {
            "json-object"
        } else {
            "json-schema"
        });
    }
    let request = ProviderRequest {
        operations: vec![
            if speech {
                "transcribe"
            } else if decisions {
                "decide"
            } else {
                "summarize"
            }
            .into(),
        ],
        origins: vec![format!("https://provider.test:{port}")],
        credential_env: "RAVA_LOCAL_TEST_CREDENTIAL".into(),
        maximum_bytes: maximum,
        timeout_nanoseconds: u64::try_from(timeout.as_nanos()).unwrap(),
        adapter: Some(AdapterBinding {
            name: "fixture".into(),
            implementation: adapter.into(),
            version: "1.0.0".into(),
            config: Some(config),
        }),
    };
    let mut host = Host::real();
    host.set_credential_resolver(Arc::new(SyntheticCredentials))
        .unwrap();
    host.set_transport_policy(TransportPolicy {
        resolver: Arc::new(Loopback),
        private_addresses: [IpAddr::from([127, 0, 0, 1])].into_iter().collect(),
        additional_roots: vec![include_bytes!("../../../rava-host/tests/tls/ca.pem").to_vec()],
        ..Default::default()
    })
    .unwrap();
    let mut grants = vec![];
    if speech {
        grants.push(
            host.grant(Request {
                file_policy: None,
                name: "reader".into(),
                kind: Kind::FileRead,
                root: Some(root.into()),
                maximum: 2_000_000,
                persistence: Persistence::Written,
                provider: None,
            })
            .unwrap(),
        );
    }
    grants.push(
        host.grant(Request {
            file_policy: None,
            name: "service".into(),
            kind: Kind::ProviderGrant,
            root: None,
            maximum,
            persistence: Persistence::Written,
            provider: Some(request),
        })
        .unwrap(),
    );
    (host, grants)
}
#[cfg(test)]
pub use server::*;

#[cfg(test)]
mod server {
    use super::*;
    #[derive(Clone)]
    pub struct Reply {
        pub status: u16,
        pub headers: String,
        pub body: Vec<u8>,
        pub before: Duration,
        pub after: Duration,
        pub extra_length: usize,
    }
    impl Reply {
        pub fn json(value: serde_json::Value) -> Self {
            Self {
                status: 200,
                headers: "Content-Type: application/json\r\nx-request-id: local-request\r\n".into(),
                body: value.to_string().into_bytes(),
                before: Duration::ZERO,
                after: Duration::ZERO,
                extra_length: 0,
            }
        }
    }
    pub struct Server {
        pub port: u16,
        pub requests: Arc<Mutex<Vec<Vec<u8>>>>,
        #[allow(dead_code)]
        pub responses: Arc<Mutex<usize>>,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }
    impl Server {
        pub fn new(replies: Vec<Reply>) -> Self {
            let cert = rustls::pki_types::CertificateDer::from(
                include_bytes!("../../../rava-host/tests/tls/server.der").to_vec(),
            );
            let key = rustls::pki_types::PrivateKeyDer::Pkcs8(
                rustls::pki_types::PrivatePkcs8KeyDer::from(
                    include_bytes!("../../../rava-host/tests/tls/server-key.der").to_vec(),
                ),
            );
            let config = Arc::new(
                rustls::ServerConfig::builder()
                    .with_no_client_auth()
                    .with_single_cert(vec![cert], key)
                    .unwrap(),
            );
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let port = listener.local_addr().unwrap().port();
            let stop = Arc::new(AtomicBool::new(false));
            let requests = Arc::new(Mutex::new(Vec::new()));
            let responses = Arc::new(Mutex::new(0));
            let completed = responses.clone();
            let halted = stop.clone();
            let observed = requests.clone();
            let pending = Arc::new(Mutex::new(VecDeque::from(replies)));
            let thread = std::thread::spawn(move || {
                let mut workers = vec![];
                while !halted.load(Ordering::Acquire) {
                    let socket = match listener.accept() {
                        Ok((socket, _)) => socket,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2));
                            continue;
                        }
                        Err(_) => break,
                    };
                    let config = config.clone();
                    let requests = observed.clone();
                    let responses = completed.clone();
                    let stop = halted.clone();
                    let pending = pending.clone();
                    workers.push(std::thread::spawn(move||{
                    let _=socket.set_nonblocking(false);let _=socket.set_read_timeout(Some(Duration::from_secs(3)));let _=socket.set_write_timeout(Some(Duration::from_secs(3)));
                    let Ok(connection)=rustls::ServerConnection::new(config)else{return};let mut stream=rustls::StreamOwned::new(connection,socket);let mut request=vec![];let mut chunk=[0u8;4096];
                    loop{
                        let n=match stream.read(&mut chunk){Ok(0)|Err(_)=>return,Ok(n)=>n};request.extend_from_slice(&chunk[..n]);if request.len()>2_000_000{return;}
                        if let Some(end)=request.windows(4).position(|b|b==b"\r\n\r\n"){
                            let h=String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();let length=h.lines().find_map(|s|s.strip_prefix("content-length:").and_then(|s|s.trim().parse::<usize>().ok())).unwrap_or(0);
                            if request.len()>=end+4+length{break;}
                        }
                    }
                    requests.lock().unwrap().push(request);
                    let Some(reply)=pending.lock().unwrap().pop_front()else{return};
                    let delay=|duration:Duration|{let until=Instant::now()+duration;while Instant::now()<until{if stop.load(Ordering::Acquire){return false;}std::thread::sleep(Duration::from_millis(2));}true};
                    if !delay(reply.before){return;}
                    let header=format!("HTTP/1.1 {} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n{}\r\n",reply.status,reply.body.len()+reply.extra_length,reply.headers);
                    if stream.write_all(header.as_bytes()).and_then(|_|stream.write_all(&reply.body)).and_then(|_|stream.flush()).is_err(){return;}
                    *responses.lock().unwrap() += 1;
                    delay(reply.after);
                }));
                }
                for worker in workers {
                    let _ = worker.join();
                }
            });
            Self {
                port,
                requests,
                responses,
                stop,
                thread: Some(thread),
            }
        }
        pub fn count(&self) -> usize {
            self.requests.lock().unwrap().len()
        }
    }
    impl Drop for Server {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(t) = self.thread.take() {
                t.join().unwrap();
            }
        }
    }
}
