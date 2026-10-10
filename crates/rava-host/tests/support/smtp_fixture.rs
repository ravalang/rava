//! Local SMTP peer with deterministic protocol transitions and synthetic credentials.
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
#[derive(Clone)]
pub struct Scenario {
    pub starttls: bool,
    pub offer_starttls: bool,
    pub auth: String,
    pub post_auth: String,
    pub reject_auth: bool,
    pub challenge_plain: bool,
    pub expected_credential: String,
    pub invalid_challenge: bool,
    pub rcpt: Vec<u16>,
    pub data_code: u16,
    pub final_code: u16,
    pub disconnect: &'static str,
    pub delay_at: &'static str,
    pub malformed_at: &'static str,
    pub greeting: String,
    pub size: Option<String>,
    pub reply_padding: usize,
}
impl Default for Scenario {
    fn default() -> Self {
        Self {
            starttls: false,
            offer_starttls: true,
            auth: "PLAIN LOGIN XOAUTH2 OAUTHBEARER".into(),
            post_auth: "PLAIN LOGIN XOAUTH2 OAUTHBEARER".into(),
            reject_auth: false,
            challenge_plain: false,
            expected_credential: "synthetic-mail-key".into(),
            invalid_challenge: false,
            rcpt: vec![],
            data_code: 354,
            final_code: 250,
            disconnect: "",
            delay_at: "",
            malformed_at: "",
            greeting: "220 provider.test fixture\r\n".into(),
            size: Some("2000000".into()),
            reply_padding: 0,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct Observation {
    pub commands: Vec<String>,
    pub data: Vec<u8>,
    pub tls: bool,
    pub auth_valid: bool,
    pub clear_auth: bool,
    pub final_written: bool,
    pub stage: String,
    pub error: String,
}
pub struct Server {
    pub port: u16,
    pub observed: Arc<Mutex<Vec<Observation>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
enum Wire {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ServerConnection, TcpStream>>),
}
impl Read for Wire {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(s) => s.read(b),
            Self::Tls(s) => s.read(b),
        }
    }
}
impl Write for Wire {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(s) => s.write(b),
            Self::Tls(s) => s.write(b),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Plain(s) => s.flush(),
            Self::Tls(s) => s.flush(),
        }
    }
}
fn upgrade(socket: TcpStream, config: Arc<rustls::ServerConfig>) -> Wire {
    Wire::Tls(Box::new(rustls::StreamOwned::new(
        rustls::ServerConnection::new(config).unwrap(),
        socket,
    )))
}
fn read_line(io: &mut Wire, maximum: usize) -> std::io::Result<String> {
    let mut b = Vec::new();
    while b.len() <= maximum {
        let mut byte = [0u8];
        io.read_exact(&mut byte)?;
        b.push(byte[0]);
        if b.ends_with(b"\r\n") {
            return String::from_utf8(b[..b.len() - 2].to_vec())
                .map_err(|_| std::io::Error::other("invalid command"));
        }
    }
    Err(std::io::Error::other("fixture input bound"))
}
fn write(io: &mut Wire, s: &str) -> std::io::Result<()> {
    io.write_all(s.as_bytes())?;
    io.flush()
}
fn pause(stop: &AtomicBool) {
    let until = Instant::now() + Duration::from_secs(5);
    while !stop.load(Ordering::Acquire) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn perform(
    mut io: Wire,
    s: Scenario,
    config: Arc<rustls::ServerConfig>,
    record: &Arc<Mutex<Vec<Observation>>>,
    index: usize,
    stop: &AtomicBool,
) -> std::io::Result<()> {
    let tls = !s.starttls;
    record.lock().unwrap()[index].tls = tls;
    if s.delay_at == "greeting" {
        record.lock().unwrap()[index].stage = "greeting".into();
        pause(stop);
    }
    write(&mut io, &s.greeting)?;
    let mut rcpt = 0;
    let mut tls = tls;
    loop {
        let line = read_line(&mut io, 100000)?;
        let upper = line.to_ascii_uppercase();
        let stage = if upper.starts_with("AUTH ") {
            "auth"
        } else if upper.starts_with("MAIL FROM:") {
            "mail"
        } else if upper.starts_with("RCPT TO:") {
            "rcpt"
        } else if upper == "DATA" {
            "data"
        } else if upper == "QUIT" {
            "quit"
        } else if upper == "STARTTLS" {
            "starttls"
        } else {
            "ehlo"
        };
        {
            let mut guard = record.lock().unwrap();
            let r = &mut guard[index];
            r.stage = stage.into();
            r.commands.push(if stage == "auth" {
                format!(
                    "AUTH {}",
                    line.split_ascii_whitespace().nth(1).unwrap_or("")
                )
            } else {
                line.clone()
            });
        }
        if s.disconnect == stage {
            return Ok(());
        }
        if s.delay_at == stage {
            pause(stop);
        }
        if s.malformed_at == stage {
            write(&mut io, "250-first\r\n550 wrong continuation\r\n")?;
            return Ok(());
        }
        if upper.starts_with("EHLO ") {
            let mut response = "250-provider.test\r\n".to_string();
            if s.starttls && !tls && s.offer_starttls {
                response += "250-STARTTLS\r\n";
            }
            let auth = if tls { &s.post_auth } else { &s.auth };
            if !auth.is_empty() {
                response += &format!("250-AUTH {auth}\r\n");
            }
            if let Some(size) = &s.size {
                response += &format!("250-SIZE {size}\r\n");
            }
            if s.reply_padding > 0 {
                response += &format!("250-{}\r\n", "A".repeat(s.reply_padding));
            }
            response += "250 HELP\r\n";
            write(&mut io, &response)?;
        } else if upper == "STARTTLS" {
            if tls || !s.offer_starttls {
                return Err(std::io::Error::other("unexpected TLS request"));
            }
            write(&mut io, "220 ready to upgrade\r\n")?;
            let Wire::Plain(socket) = io else {
                return Err(std::io::Error::other("already TLS"));
            };
            io = upgrade(socket, config.clone());
            tls = true;
            record.lock().unwrap()[index].tls = true;
        } else if upper.starts_with("AUTH ") {
            if !tls {
                record.lock().unwrap()[index].clear_auth = true;
                return Err(std::io::Error::other("cleartext auth"));
            }
            let mut parts = line.split_ascii_whitespace();
            parts.next();
            let mechanism = parts.next().unwrap_or("");
            if s.invalid_challenge {
                write(&mut io, "334 invalid??\r\n")?;
                assert_eq!(read_line(&mut io, 100000)?, "*");
                write(&mut io, "501 authentication cancelled\r\n")?;
                return Ok(());
            }
            assert!(line.len() + 2 <= 512);
            let valid = if mechanism == "LOGIN" {
                write(&mut io, "334 VXNlcm5hbWU6\r\n")?;
                let user = STANDARD
                    .decode(read_line(&mut io, 100000)?)
                    .unwrap_or_default();
                write(&mut io, "334 UGFzc3dvcmQ6\r\n")?;
                let password = STANDARD
                    .decode(read_line(&mut io, 100000)?)
                    .unwrap_or_default();
                user == b"user@example.test" && password == s.expected_credential.as_bytes()
            } else {
                let mut data = parts.next().unwrap_or("").to_owned();
                if data.is_empty() || (mechanism == "PLAIN" && s.challenge_plain) {
                    write(&mut io, "334 \r\n")?;
                    data = read_line(&mut io, 100000)?;
                }
                let decoded = STANDARD.decode(data).unwrap_or_default();
                let expected = match mechanism {
                    "PLAIN" => format!("\0user@example.test\0{}", s.expected_credential),
                    "XOAUTH2" => format!(
                        "user=user@example.test\x01auth=Bearer {}\x01\x01",
                        s.expected_credential
                    ),
                    "OAUTHBEARER" => format!(
                        "n,a=user@example.test,\x01auth=Bearer {}\x01\x01",
                        s.expected_credential
                    ),
                    _ => String::new(),
                };
                !expected.is_empty() && decoded == expected.as_bytes()
            };
            record.lock().unwrap()[index].auth_valid = valid;
            if s.reject_auth && matches!(mechanism, "XOAUTH2" | "OAUTHBEARER") {
                write(&mut io, "334 eyJzdGF0dXMiOiI0MDEifQ==\r\n")?;
                let empty = read_line(&mut io, 100000)?;
                assert_eq!(
                    empty,
                    if mechanism == "OAUTHBEARER" {
                        "AQ=="
                    } else {
                        ""
                    }
                );
            }
            write(
                &mut io,
                if valid && !s.reject_auth {
                    "235 authenticated\r\n"
                } else {
                    "535 rejected\r\n"
                },
            )?;
        } else if upper.starts_with("MAIL FROM:") {
            assert!(tls);
            write(&mut io, "250 sender accepted\r\n")?;
        } else if upper.starts_with("RCPT TO:") {
            let code = s.rcpt.get(rcpt).copied().unwrap_or(250);
            rcpt += 1;
            write(&mut io, &format!("{code} recipient response\r\n"))?;
        } else if upper == "DATA" {
            write(&mut io, &format!("{} data response\r\n", s.data_code))?;
            if s.data_code != 354 {
                continue;
            }
            let mut body = Vec::new();
            loop {
                let line = read_line(&mut io, 2000)?;
                if line == "." {
                    break;
                }
                let line = if line.starts_with("..") {
                    &line[1..]
                } else {
                    &line
                };
                body.extend_from_slice(line.as_bytes());
                body.extend_from_slice(b"\r\n");
                if body.len() > 3_000_000 {
                    return Err(std::io::Error::other("fixture body bound"));
                }
            }
            {
                let mut guard = record.lock().unwrap();
                guard[index].data = body;
                guard[index].stage = "final".into();
            }
            if s.disconnect == "final" {
                return Ok(());
            }
            if s.delay_at == "final" {
                pause(stop);
            }
            if s.malformed_at == "final" {
                write(&mut io, "BAD reply\r\n")?;
                return Ok(());
            }
            write(
                &mut io,
                &format!("{} queued as fixture-queue-id\r\n", s.final_code),
            )?;
            record.lock().unwrap()[index].final_written = true;
        } else if upper == "QUIT" {
            write(&mut io, "221 closing\r\n")?;
            return Ok(());
        } else {
            write(&mut io, "500 unexpected command\r\n")?;
            return Ok(());
        }
    }
}
impl Server {
    pub fn new(s: Scenario) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let observed = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let o = observed.clone();
        let halted = stop.clone();
        let config = Arc::new(
            rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(
                    vec![rustls::pki_types::CertificateDer::from(
                        include_bytes!("../tls/server.der").to_vec(),
                    )],
                    rustls::pki_types::PrivateKeyDer::Pkcs8(
                        rustls::pki_types::PrivatePkcs8KeyDer::from(
                            include_bytes!("../tls/server-key.der").to_vec(),
                        ),
                    ),
                )
                .unwrap(),
        );
        let thread = std::thread::spawn(move || {
            let mut workers = vec![];
            while !halted.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((socket, _)) => {
                        socket.set_nonblocking(false).unwrap();
                        socket.set_nodelay(true).unwrap();
                        socket
                            .set_read_timeout(Some(Duration::from_secs(2)))
                            .unwrap();
                        socket
                            .set_write_timeout(Some(Duration::from_secs(2)))
                            .unwrap();
                        let index = {
                            let mut r = o.lock().unwrap();
                            let n = r.len();
                            r.push(Observation::default());
                            n
                        };
                        let o = o.clone();
                        let stopped = halted.clone();
                        let s = s.clone();
                        let c = config.clone();
                        workers.push(std::thread::spawn(move || {
                            let io = if s.starttls {
                                Wire::Plain(socket)
                            } else {
                                upgrade(socket, c.clone())
                            };
                            if let Err(e) = perform(io, s, c, &o, index, &stopped) {
                                o.lock().unwrap()[index].error = e.to_string();
                            }
                        }));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2))
                    }
                    Err(_) => break,
                }
            }
            for t in workers {
                t.join().unwrap();
            }
        });
        Self {
            port,
            observed,
            stop,
            thread: Some(thread),
        }
    }
    pub fn count(&self) -> usize {
        self.observed.lock().unwrap().len()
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
