//! One authenticated SMTP transaction over host-authorized TLS.
use crate::{
    Host,
    providers::{ProviderHandle, ProviderState},
    transport::{Cancellation, Executor, TransportPolicy},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rava_services::{
    Configuration,
    contracts::*,
    intelligence::ServiceLimits,
    mail::{self, Email, MailError},
};
use rustls::pki_types::{CertificateDer, ServerName, pem::PemObject};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Instant, SystemTime},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpStream,
};
use zeroize::Zeroizing;
static SERIAL: AtomicU64 = AtomicU64::new(0);
trait Socket: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Socket for T {}
type Channel = BufReader<Box<dyn Socket>>;
struct Admission(Arc<AtomicUsize>);
impl Drop for Admission {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
struct Progress {
    report: DeliveryReport,
    phase: u8,
    settled: bool,
}
#[derive(Debug)]
struct Reply {
    code: u16,
    lines: Vec<String>,
}
async fn reply(io: &mut Channel, maximum: usize) -> Result<Reply, MailError> {
    reply_with_bound(io, maximum, 512).await
}
async fn reply_with_bound(
    io: &mut Channel,
    maximum: usize,
    line_limit: usize,
) -> Result<Reply, MailError> {
    let mut lines = vec![];
    let mut total = 0usize;
    let mut expected = None;
    loop {
        let mut line = Vec::new();
        loop {
            let available = io
                .fill_buf()
                .await
                .map_err(|_| MailIssue::InvalidResponse)?;
            if available.is_empty() {
                return Err(MailIssue::InvalidResponse);
            }
            let length = available
                .iter()
                .position(|b| *b == b'\n')
                .map_or(available.len(), |n| n + 1);
            let end = available[length - 1] == b'\n';
            if line.len().saturating_add(length) > line_limit
                || total.saturating_add(length) > maximum
            {
                return Err(mail::other("smtp_reply_limit"));
            }
            line.extend_from_slice(&available[..length]);
            io.consume(length);
            total += length;
            if end {
                break;
            }
        }
        if line.len() < 5
            || !line.ends_with(b"\r\n")
            || !line[..3].iter().all(u8::is_ascii_digit)
            || (line.len() > 5
                && !line[4..line.len() - 2]
                    .iter()
                    .all(|b| *b == b'\t' || (0x20..=0x7e).contains(b)))
        {
            return Err(MailIssue::InvalidResponse);
        }
        let code = u16::from(line[0] - b'0') * 100
            + u16::from(line[1] - b'0') * 10
            + u16::from(line[2] - b'0');
        if !(200..600).contains(&code) || expected.is_some_and(|e| e != code) {
            return Err(MailIssue::InvalidResponse);
        }
        expected = Some(code);
        if line.len() == 5 {
            lines.push(String::new());
            return Ok(Reply { code, lines });
        }
        if !matches!(line[3], b' ' | b'-') {
            return Err(MailIssue::InvalidResponse);
        }
        let text = String::from_utf8(line[4..line.len() - 2].to_vec())
            .map_err(|_| MailIssue::InvalidResponse)?;
        lines.push(text);
        if line[3] == b' ' {
            return Ok(Reply { code, lines });
        }
    }
}
async fn command_with_bound(
    io: &mut Channel,
    line: &str,
    maximum: usize,
    command_limit: usize,
    reply_limit: usize,
) -> Result<Reply, MailError> {
    if line.contains(['\r', '\n', '\0'])
        || line.len().saturating_add(2) > maximum.min(command_limit)
    {
        return Err(mail::other("smtp_command_limit"));
    }
    io.write_all(line.as_bytes())
        .await
        .map_err(|_| MailIssue::Unavailable)?;
    io.write_all(b"\r\n")
        .await
        .map_err(|_| MailIssue::Unavailable)?;
    io.flush().await.map_err(|_| MailIssue::Unavailable)?;
    reply_with_bound(io, maximum, reply_limit).await
}
async fn command(io: &mut Channel, line: &str, maximum: usize) -> Result<Reply, MailError> {
    command_with_bound(io, line, maximum, 512, 512).await
}
async fn auth_line(
    io: &mut Channel,
    line: &str,
    maximum: usize,
    initial: bool,
) -> Result<Reply, MailError> {
    let reply = command_with_bound(
        io,
        line,
        maximum,
        if initial { 512 } else { maximum },
        maximum,
    )
    .await?;
    if reply.code == 334 && (reply.lines.len() != 1 || STANDARD.decode(&reply.lines[0]).is_err()) {
        let _ = command(io, "*", maximum).await;
        return Err(MailIssue::InvalidResponse);
    }
    Ok(reply)
}

fn expected(r: Reply, code: u16) -> Result<Reply, MailError> {
    if r.code == code {
        Ok(r)
    } else {
        Err(if r.code >= 500 {
            MailIssue::Denied
        } else if r.code >= 400 {
            MailIssue::Unavailable
        } else {
            MailIssue::InvalidResponse
        })
    }
}
async fn ehlo(
    io: &mut Channel,
    name: &str,
    maximum: usize,
) -> Result<BTreeMap<String, Vec<String>>, MailError> {
    let r = expected(command(io, &format!("EHLO {name}"), maximum).await?, 250)?;
    let mut capabilities = BTreeMap::new();
    for line in r.lines.iter().skip(1) {
        let mut fields = line.split_ascii_whitespace();
        let Some(key) = fields.next() else { continue };
        let key = key.to_ascii_uppercase();
        if capabilities
            .insert(key, fields.map(str::to_owned).collect())
            .is_some()
        {
            return Err(MailIssue::InvalidResponse);
        }
    }
    Ok(capabilities)
}
fn roots(policy: &TransportPolicy) -> Result<rustls::ClientConfig, MailError> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    for pem in &policy.additional_roots {
        let mut count = 0;
        for cert in CertificateDer::pem_slice_iter(pem) {
            roots
                .add(cert.map_err(|_| MailIssue::Denied)?)
                .map_err(|_| MailIssue::Denied)?;
            count += 1;
        }
        if count == 0 {
            return Err(MailIssue::Denied);
        }
    }
    Ok(rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth())
}
async fn tls(
    stream: Box<dyn Socket>,
    host: &str,
    policy: &TransportPolicy,
) -> Result<Channel, MailError> {
    let connector = tokio_rustls::TlsConnector::from(Arc::new(roots(policy)?));
    let name = ServerName::try_from(host.to_owned()).map_err(|_| MailIssue::Denied)?;
    let stream = connector
        .connect(name, stream)
        .await
        .map_err(|_| MailIssue::Denied)?;
    Ok(BufReader::with_capacity(4096, Box::new(stream)))
}
fn auth_response(r: Reply) -> Result<(), MailError> {
    match r.code {
        235 => Ok(()),
        400..=499 => Err(MailIssue::Unavailable),
        500..=599 => Err(MailIssue::InvalidCredential),
        _ => Err(MailIssue::InvalidResponse),
    }
}
async fn authenticate(
    io: &mut Channel,
    state: &ProviderState,
    c: &Configuration,
    caps: &BTreeMap<String, Vec<String>>,
    maximum: usize,
) -> Result<(), MailError> {
    let config = &c.canonical;
    let mechanism = config["authentication"].as_str().ok_or(MailIssue::Denied)?;
    if mechanism == "none" {
        return Ok(());
    }
    let mechanism = mechanism.to_ascii_uppercase();
    if !caps
        .get("AUTH")
        .is_some_and(|v| v.iter().any(|v| v.eq_ignore_ascii_case(&mechanism)))
    {
        return Err(MailIssue::UnsupportedFeature);
    }
    let user = config["username"].as_str().ok_or(MailIssue::Denied)?;
    let secret = {
        let guard = state.secret.lock().map_err(|_| MailIssue::Denied)?;
        Zeroizing::new(
            guard
                .as_ref()
                .map_err(|_| MailIssue::Denied)?
                .as_ref()
                .ok_or(MailIssue::Denied)?
                .expose()
                .to_owned(),
        )
    };
    if state.revoked.is_cancelled() {
        return Err(MailIssue::Cancelled(CommitState::NotSubmitted));
    }
    if mechanism == "LOGIN" {
        let r = auth_line(io, "AUTH LOGIN", maximum, true).await?;
        if r.code != 334 {
            return auth_response(r);
        }
        let user = Zeroizing::new(STANDARD.encode(user));
        let r = auth_line(io, &user, maximum, false).await?;
        if r.code != 334 {
            return auth_response(r);
        }
        let password = Zeroizing::new(STANDARD.encode(secret.as_bytes()));
        return auth_response(auth_line(io, &password, maximum, false).await?);
    }
    let plain = Zeroizing::new(match mechanism.as_str() {
        "PLAIN" => format!("\0{user}\0{}", secret.as_str()),
        "XOAUTH2" => format!("user={user}\x01auth=Bearer {}\x01\x01", secret.as_str()),
        "OAUTHBEARER" => format!(
            "n,a={},\x01auth=Bearer {}\x01\x01",
            user.replace('=', "=3D").replace(',', "=2C"),
            secret.as_str()
        ),
        _ => return Err(MailIssue::UnsupportedFeature),
    });
    let encoded = Zeroizing::new(STANDARD.encode(plain.as_bytes()));
    let initial = Zeroizing::new(format!("AUTH {mechanism} {}", encoded.as_str()));
    let mut response = if initial.len() + 2 <= 512 {
        auth_line(io, &initial, maximum, true).await?
    } else {
        let challenge = auth_line(io, &format!("AUTH {mechanism}"), maximum, true).await?;
        if challenge.code != 334 {
            return auth_response(challenge);
        }
        auth_line(io, &encoded, maximum, false).await?
    };
    if response.code == 334 {
        // PLAIN's initial response can be solicited; OAuth error continuations are protocol-specific.
        response = auth_line(
            io,
            match mechanism.as_str() {
                "PLAIN" => encoded.as_str(),
                "OAUTHBEARER" => "AQ==",
                _ => "",
            },
            maximum,
            false,
        )
        .await?;
    }
    auth_response(response)
}
struct Submission {
    state: Arc<ProviderState>,
    config: Configuration,
    policy: Arc<TransportPolicy>,
    mime: Vec<u8>,
    sender: String,
    id: String,
    maximum: usize,
}
async fn transaction(s: &Submission, progress: &mut Progress) -> Result<(), MailError> {
    let endpoint = url::Url::parse(s.state.request.origins.first().ok_or(MailIssue::Denied)?)
        .map_err(|_| MailIssue::Denied)?;
    let host = endpoint
        .host_str()
        .ok_or(MailIssue::Denied)?
        .trim_start_matches('[')
        .trim_end_matches(']');
    let port = endpoint.port().ok_or(MailIssue::Denied)?;
    let addresses = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else {
        s.policy
            .resolver
            .resolve(host.into(), port, s.policy.maximum_addresses)
            .await
            .map_err(|_| MailIssue::Unavailable)?
    };
    if addresses.is_empty()
        || addresses.len() > s.policy.maximum_addresses
        || addresses
            .iter()
            .any(|a| a.port() != port || !s.policy.allows_address(a.ip()))
    {
        return Err(MailIssue::Denied);
    }
    let mut connected = None;
    for address in addresses {
        if let Ok(stream) = TcpStream::connect(address).await {
            connected = Some(stream);
            break;
        }
    }
    let stream = connected.ok_or(MailIssue::Unavailable)?;
    stream
        .set_nodelay(true)
        .map_err(|_| MailIssue::Unavailable)?;
    let mut io = if endpoint.scheme() == "smtps" {
        tls(Box::new(stream), host, &s.policy).await?
    } else {
        BufReader::with_capacity(4096, Box::new(stream) as Box<dyn Socket>)
    };
    expected(reply(&mut io, s.maximum).await?, 220)?;
    let name = s.config.canonical["ehlo_name"]
        .as_str()
        .ok_or(MailIssue::Denied)?;
    let mut caps = ehlo(&mut io, name, s.maximum).await?;
    if endpoint.scheme() == "smtp" {
        if !caps.contains_key("STARTTLS") {
            return Err(MailIssue::UnsupportedFeature);
        }
        expected(command(&mut io, "STARTTLS", s.maximum).await?, 220)?;
        if !io.buffer().is_empty() {
            return Err(MailIssue::InvalidResponse);
        }
        io = tls(io.into_inner(), host, &s.policy).await?;
        caps = ehlo(&mut io, name, s.maximum).await?;
    }
    authenticate(&mut io, &s.state, &s.config, &caps, s.maximum).await?;
    let size = caps.get("SIZE");
    if let Some(values) = size {
        if values.len() > 1 {
            return Err(MailIssue::InvalidResponse);
        }
        if let Some(value) = values.first() {
            let max = value
                .parse::<u64>()
                .map_err(|_| MailIssue::InvalidResponse)?;
            if max != 0 && (s.mime.len() as u128) > max as u128 {
                return Err(mail::other("smtp_message_limit"));
            }
        }
    }
    let mail = if size.is_some() {
        format!("MAIL FROM:<{}> SIZE={}", s.sender, s.mime.len())
    } else {
        format!("MAIL FROM:<{}>", s.sender)
    };
    expected(command(&mut io, &mail, s.maximum).await?, 250)?;
    progress.phase = 1;
    let mut accepted = BTreeSet::new();
    for (index, recipient) in progress.report.recipients.iter_mut().enumerate() {
        let r = command(
            &mut io,
            &format!("RCPT TO:<{}>", recipient.recipient),
            s.maximum,
        )
        .await?;
        match r.code {
            250..=252 => {
                accepted.insert(index);
            }
            421 => return Err(MailIssue::Unavailable),
            400..=599 => {
                recipient.state = MailObservation::Rejected;
                recipient.receipt = Some(format!("smtp:{}", r.code));
            }
            _ => return Err(MailIssue::InvalidResponse),
        }
    }
    if accepted.is_empty() {
        progress.report.commitment = CommitState::Rejected;
        progress.settled = true;
        let _ = command(&mut io, "QUIT", s.maximum).await;
        return Ok(());
    }
    let data = command(&mut io, "DATA", s.maximum).await?;
    if data.code != 354 {
        if data.code >= 400 {
            for i in accepted {
                progress.report.recipients[i].state = MailObservation::Rejected;
                progress.report.recipients[i].receipt = Some(format!("smtp:{}", data.code));
            }
            progress.report.commitment = CommitState::Rejected;
            progress.settled = true;
            return Ok(());
        }
        return Err(MailIssue::InvalidResponse);
    }
    progress.phase = 2;
    // Every MIME payload line is CRLF framed and bounded before network execution.
    for line in s.mime.split_inclusive(|b| *b == b'\n') {
        if line.first() == Some(&b'.') {
            io.write_all(b".")
                .await
                .map_err(|_| MailIssue::Unavailable)?;
        }
        io.write_all(line)
            .await
            .map_err(|_| MailIssue::Unavailable)?;
    }
    progress.phase = 3;
    progress.report.commitment = CommitState::Unknown;
    io.write_all(b".\r\n")
        .await
        .map_err(|_| MailIssue::Unavailable)?;
    io.flush().await.map_err(|_| MailIssue::Unavailable)?;
    let final_reply = reply(&mut io, s.maximum).await?;
    if final_reply.code == 250 {
        mail::acknowledge(&mut progress.report, &s.id);
    } else if final_reply.code >= 400 {
        for i in accepted {
            progress.report.recipients[i].state = MailObservation::Rejected;
            progress.report.recipients[i].receipt = Some(format!("smtp:{}", final_reply.code));
        }
        progress.report.commitment = CommitState::Rejected;
    } else {
        return Err(MailIssue::InvalidResponse);
    }
    progress.settled = true;
    let _ = command(&mut io, "QUIT", s.maximum).await;
    Ok(())
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn submit(
    host: &Host,
    provider: ProviderHandle,
    config: &Configuration,
    to: &[String],
    email: &Email,
    sender: &str,
    limits: ServiceLimits,
    cancel: Cancellation,
    deadline: Instant,
) -> Result<DeliveryReport, MailError> {
    let state = host
        .providers
        .states
        .get(&provider.grant.index)
        .ok_or(MailIssue::Denied)?
        .clone();
    let now = SystemTime::now();
    let epoch = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| mail::other("mail_clock"))?;
    let id = format!(
        "{:x}.{:x}.{:x}@rava.invalid",
        epoch.as_nanos(),
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    );
    let date = httpdate::fmt_http_date(now).replace(" GMT", " +0000");
    let mime = mail::mime(email, to, sender, &id, &date, limits)?;
    if mime.split(|b| *b == b'\n').any(|l| l.len() > 999) {
        return Err(MailIssue::InvalidDocument);
    }
    let report = mail::report(config, email, to, sender)?;
    let policy = host.providers.policy.clone();
    host.providers
        .active
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            n.checked_add(1)
                .filter(|n| *n <= policy.maximum_concurrent_requests)
        })
        .map_err(|_| MailIssue::Unavailable)?;
    let admission = Admission(host.providers.active.clone());
    let executor = host
        .providers
        .executor
        .get_or_init(Executor::start)
        .as_ref()
        .map_err(|_| MailIssue::Unavailable)?;
    let s = Submission {
        state: state.clone(),
        config: config.clone(),
        policy: policy.clone(),
        mime,
        sender: sender.into(),
        id,
        maximum: policy
            .maximum_header_bytes
            .min(limits.response_bytes)
            .min(limits.scratch_bytes),
    };
    executor.run_task(async move {
        let _admission=admission;let mut progress=Progress{report,phase:0,settled:false};
        let outcome=tokio::select!{biased;
            _=state.revoked.cancelled()=>Err(MailIssue::Cancelled(CommitState::NotSubmitted)),
            _=cancel.cancelled()=>Err(MailIssue::Cancelled(CommitState::NotSubmitted)),
            _=tokio::time::sleep_until(tokio::time::Instant::from_std(deadline))=>Err(MailIssue::DeadlineExceeded(CommitState::NotSubmitted)),
            result=transaction(&s,&mut progress)=>result,
        };
        match outcome {
            Ok(()) if progress.report.recipients.iter().all(|r|r.state==MailObservation::Accepted)=>Ok(progress.report),
            Ok(())=>Err(mail::partial(progress.report,TerminationReason::ProviderStopped)),
            Err(e)=>{
                let reason=match &e{MailIssue::Cancelled(_)=>TerminationReason::Cancelled,MailIssue::DeadlineExceeded(_)=>TerminationReason::DeadlineExceeded,_=>TerminationReason::Truncated};
                if progress.phase>0||progress.settled {return Err(mail::partial(progress.report,reason));}
                Err(e)
            }
        }
    }).map_err(|_|mail::other("mail_executor"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn parse_bytes(bytes: Vec<u8>, limit: usize) -> Result<Reply, MailError> {
        let (mut writer, reader) = tokio::io::duplex(1024);
        let sender = tokio::spawn(async move {
            let _ = writer.write_all(&bytes).await;
        });
        let mut reader: Channel = BufReader::new(Box::new(reader));
        let result = reply(&mut reader, limit).await;
        drop(reader);
        sender.await.unwrap();
        result
    }
    #[test]
    fn smtp_reply_parser_handles_fragmentation_and_multiline_bounds() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            for input in [
                b"250\r\n".as_slice(),
                b"250 \r\n",
                b"250-first\r\n250 second\r\n",
            ] {
                for split in 1..input.len() {
                    let (mut w, r) = tokio::io::duplex(1);
                    let data = input.to_vec();
                    let sender = tokio::spawn(async move {
                        w.write_all(&data[..split]).await.unwrap();
                        tokio::task::yield_now().await;
                        w.write_all(&data[split..]).await.unwrap();
                    });
                    let mut reader: Channel = BufReader::new(Box::new(r));
                    assert_eq!(reply(&mut reader, 1024).await.unwrap().code, 250);
                    sender.await.unwrap();
                }
            }
            assert!(
                parse_bytes(
                    [b"250-".as_slice(), &vec![b'a'; 600], b"\r\n250 end\r\n"].concat(),
                    4096
                )
                .await
                .is_err()
            );
            assert!(
                parse_bytes(b"250-a\r\n250-b\r\n250 c\r\n".to_vec(), 15)
                    .await
                    .is_err()
            );
        });
    }
    #[test]
    fn smtp_reply_parser_rejects_malformed_generated_inputs_without_panics() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            for input in [
                b"".as_slice(),
                b"2\r\n",
                b"25\r\n",
                b"250x\r\n",
                b"250\n",
                b"250 bad\0text\r\n",
                b"250-first\r\n251 second\r\n",
                b"099 bad\r\n",
                b"999 bad\r\n",
                b"250-unterminated\r\n",
            ] {
                assert!(
                    parse_bytes(input.to_vec(), 1024).await.is_err(),
                    "{input:?}"
                );
            }
            for n in 0..512usize {
                let mut b = vec![b'x'; n];
                if n > 4 {
                    b[0] = b'2';
                    b[1] = b'5';
                    b[2] = b'0';
                    b[3] = 0;
                }
                b.extend_from_slice(b"\r\n");
                assert!(parse_bytes(b, 1024).await.is_err());
            }
        });
    }
}
