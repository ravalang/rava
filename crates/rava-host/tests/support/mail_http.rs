//! Synthetic HTTPS mail endpoint with a provider-side idempotency ledger.
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
#[derive(Clone)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
    pub headers: String,
    pub extra_length: usize,
    pub before: Duration,
    pub after: Duration,
}
impl Reply {
    pub fn json(status: u16, value: serde_json::Value) -> Self {
        Self {
            status,
            body: value.to_string().into_bytes(),
            headers: "Content-Type: application/json\r\n".into(),
            extra_length: 0,
            before: Duration::ZERO,
            after: Duration::ZERO,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Request {
    pub route: String,
    pub key: Option<String>,
    pub authorized: bool,
    pub body: Vec<u8>,
}
enum Mode {
    Script(VecDeque<Reply>),
    Ledger(BTreeMap<String, (Vec<u8>, String)>),
}
pub struct Server {
    pub port: u16,
    pub requests: Arc<Mutex<Vec<Request>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
fn pause(time: Duration, stop: &AtomicBool) {
    let until = Instant::now() + time;
    while Instant::now() < until && !stop.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(2));
    }
}
impl Server {
    pub fn scripted(replies: Vec<Reply>) -> Self {
        Self::start(Mode::Script(replies.into()))
    }
    pub fn ledger() -> Self {
        Self::start(Mode::Ledger(Default::default()))
    }
    fn start(mode: Mode) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(vec![]));
        let stop = Arc::new(AtomicBool::new(false));
        let pending = Arc::new(Mutex::new(mode));
        let observed = requests.clone();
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
            let mut jobs = vec![];
            while !halted.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((socket, _)) => {
                        socket.set_nonblocking(false).unwrap();
                        socket.set_nodelay(true).unwrap();
                        socket
                            .set_read_timeout(Some(Duration::from_secs(3)))
                            .unwrap();
                        socket
                            .set_write_timeout(Some(Duration::from_secs(3)))
                            .unwrap();
                        let c = config.clone();
                        let o = observed.clone();
                        let p = pending.clone();
                        let stop = halted.clone();
                        jobs.push(std::thread::spawn(move||{let mut io=rustls::StreamOwned::new(rustls::ServerConnection::new(c).unwrap(),socket);let result=(||->std::io::Result<()>{
                let mut bytes=vec![];let header_end=loop{let mut b=[0;2048];let n=io.read(&mut b)?;if n==0{return Ok(());}bytes.extend_from_slice(&b[..n]);if let Some(end)=bytes.windows(4).position(|b|b==b"\r\n\r\n"){break end+4;}
 if bytes.len()>131072{return Ok(());}};
                let header=String::from_utf8_lossy(&bytes[..header_end]);let mut lines=header.lines();let route=lines.next().unwrap_or("").to_owned();let mut headers=BTreeMap::new();
                for line in lines{if let Some((name,value))=line.split_once(':'){headers.insert(name.to_ascii_lowercase(),value.trim().to_owned());}}
                let length=headers.get("content-length").and_then(|s|s.parse::<usize>().ok()).unwrap_or(0);if length>2_000_000{return Ok(());}
                while bytes.len()<header_end+length{let mut b=[0;2048];let n=io.read(&mut b)?;if n==0{return Ok(());}bytes.extend_from_slice(&b[..n]);}
                let body=bytes[header_end..header_end+length].to_vec();let key=headers.get("idempotency-key").cloned();let authorized=headers.get("authorization").is_some_and(|v|v==&format!("Bearer {}","synthetic-mail-key"));
                let mut response={let mut mode=p.lock().unwrap();match &mut *mode{
                    Mode::Script(replies)=>replies.pop_front().unwrap_or_else(||Reply::json(500,serde_json::json!({"error":"fixture_exhausted"}))),
                    Mode::Ledger(ledger)=>match &key{Some(key)=>{if let Some((prior,id))=ledger.get(key){if *prior==body{Reply::json(200,serde_json::json!({"id":id}))}else{Reply::json(409,serde_json::json!({"name":"invalid_idempotent_request"}))}}else{let id=format!("mail-{}",ledger.len()+1);ledger.insert(key.clone(),(body.clone(),id.clone()));Reply::json(200,serde_json::json!({"id":id}))}},None=>Reply::json(200,serde_json::json!({"id":"mail-unkeyed"}))}
                }};
                if !authorized{response=Reply::json(401,serde_json::json!({"name":"invalid_api_key"}));}
                o.lock().unwrap().push(Request{route,key,authorized,body});pause(response.before,&stop);
                io.write_all(format!("HTTP/1.1 {} fixture\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n",response.status,response.headers,response.body.len()+response.extra_length).as_bytes())?;io.write_all(&response.body)?;io.flush()?;pause(response.after,&stop);Ok(())})();let _=result;}));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2))
                    }
                    Err(_) => break,
                }
            }
            for job in jobs {
                job.join().unwrap();
            }
        });
        Self {
            port,
            requests,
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
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}
