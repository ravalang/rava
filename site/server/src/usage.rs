//! Usage records: one JSON line per request in `<usage>/YYYY-MM-DD.jsonl`, kept without a time
//! limit. A record holds the full client address, the full referrer and user agent, country and
//! region, and, only after the reader accepted cookies, the visitor and session identifiers.

use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Download {
    pub file: String,
    pub version: Option<String>,
    pub platform: Option<String>,
    /// `archive`, `checksum` or `installer`.
    pub role: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Event {
    /// UTC time, RFC 3339.
    pub t: String,
    pub addr: String,
    pub method: String,
    pub path: String,
    pub query: Option<String>,
    pub status: u16,
    pub bytes: Option<u64>,
    pub host: Option<String>,
    pub referrer: Option<String>,
    pub user_agent: Option<String>,
    pub browser: String,
    pub bot: bool,
    pub country: Option<String>,
    pub region: Option<String>,
    /// `accepted`, `rejected` or `none`.
    pub consent: String,
    pub visitor: Option<String>,
    pub session: Option<String>,
    /// `page`, `asset`, `download`, `search`, `api` or `other`.
    pub kind: String,
    /// The release or language version in a `/docs/<v>/` or `/spec/<v>/` address.
    pub version: Option<String>,
    pub search: Option<String>,
    pub download: Option<Download>,
}

pub fn browser_family(user_agent: &str) -> &'static str {
    let ua = user_agent.to_ascii_lowercase();
    // Order matters: Edge and Opera also say Chrome, and Chrome also says Safari.
    for (needle, family) in [
        ("edg/", "Edge"),
        ("edga/", "Edge"),
        ("edgios/", "Edge"),
        ("opr/", "Opera"),
        ("opera", "Opera"),
        ("firefox", "Firefox"),
        ("fxios", "Firefox"),
        ("chrome", "Chrome"),
        ("crios", "Chrome"),
        ("safari", "Safari"),
        ("curl/", "curl"),
        ("wget", "Wget"),
        ("python", "Python"),
        ("go-http-client", "Go"),
    ] {
        if ua.contains(needle) {
            return family;
        }
    }
    "Other"
}

pub fn is_bot(user_agent: &str) -> bool {
    let ua = user_agent.to_ascii_lowercase();
    ua.is_empty()
        || [
            "bot",
            "crawl",
            "spider",
            "slurp",
            "curl/",
            "wget",
            "python",
            "go-http-client",
            "headless",
            "monitor",
            "preview",
            "scrapy",
            "httpclient",
            "java/",
            "libwww",
        ]
        .iter()
        .any(|needle| ua.contains(needle))
}

/// A release archive or checksum, as `rava-<version>-<target>.tar.gz[.sha256]`, or the installer.
pub fn download_of(path: &str) -> Option<Download> {
    if path == "/install.sh" {
        return Some(Download {
            file: "install.sh".into(),
            version: None,
            platform: None,
            role: "installer".into(),
        });
    }
    let rest = path.strip_prefix("/releases/")?;
    let file = rest.rsplit('/').next()?.to_owned();
    let (stem, role) = if let Some(stem) = file.strip_suffix(".tar.gz.sha256") {
        (stem, "checksum")
    } else if let Some(stem) = file.strip_suffix(".tar.gz") {
        (stem, "archive")
    } else {
        return None;
    };
    let stem = stem.strip_prefix("rava-")?;
    // The version never contains the first `-aarch64`/`-x86_64` style target word.
    let split = ["-aarch64-", "-x86_64-", "-arm64-"]
        .iter()
        .filter_map(|marker| stem.find(marker))
        .min()?;
    Some(Download {
        version: Some(stem[..split].to_owned()),
        platform: Some(stem[split + 1..].to_owned()),
        role: role.into(),
        file,
    })
}

/// `/docs/0.0.2-rc-5/...` and `/spec/0.0.2/...` name a version.
pub fn page_version(path: &str) -> Option<String> {
    let mut parts = path.trim_start_matches('/').split('/');
    match (parts.next(), parts.next()) {
        (Some("docs" | "spec"), Some(version)) if !version.is_empty() && version != "latest" => {
            Some(version.to_owned())
        }
        _ => None,
    }
}

pub fn classify(path: &str, query: Option<&str>) -> &'static str {
    // Next.js prefetches the data of linked pages as `__next.*.txt` files next to them.
    if path.starts_with("/_next/") || path.contains("/__next.") {
        "asset"
    } else if download_of(path).is_some() {
        "download"
    } else if path == "/api/search"
        || (path == "/search/" && query.is_some_and(|q| q.contains("q=")))
    {
        "search"
    } else if path.starts_with("/api/") {
        "api"
    } else if path.ends_with('/') || path.ends_with(".html") {
        "page"
    } else {
        "other"
    }
}

pub fn now() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .expect("a valid timestamp")
}

/// `2026-10-11` from `2026-10-11T12:00:00Z`.
pub fn day_of(timestamp: &str) -> &str {
    timestamp.get(..10).unwrap_or("unknown")
}

enum Message {
    Event(Box<Event>),
    Flush(oneshot::Sender<()>),
}

/// Sends events to a task that appends them to the daily files.
#[derive(Clone)]
pub struct Recorder {
    sender: mpsc::UnboundedSender<Message>,
}

impl Recorder {
    pub fn record(&self, event: Event) {
        let _ = self.sender.send(Message::Event(Box::new(event)));
    }

    /// Returns when every event sent before the call is on disk.
    pub async fn flush(&self) {
        let (done, wait) = oneshot::channel();
        if self.sender.send(Message::Flush(done)).is_ok() {
            let _ = wait.await;
        }
    }
}

/// Create the usage folder (readable by its owner only) and start the writer task.
pub fn start(directory: &Path) -> std::io::Result<Recorder> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    let directory: PathBuf = directory.to_path_buf();
    let (sender, mut receiver) = mpsc::unbounded_channel::<Message>();
    tokio::spawn(async move {
        let mut batch = Vec::new();
        while receiver.recv_many(&mut batch, 256).await > 0 {
            let mut events = Vec::new();
            let mut flushes = Vec::new();
            for message in batch.drain(..) {
                match message {
                    Message::Event(event) => events.push(*event),
                    Message::Flush(done) => flushes.push(done),
                }
            }
            if !events.is_empty() {
                let target = directory.clone();
                let _ = tokio::task::spawn_blocking(move || append(&target, &events)).await;
            }
            for done in flushes {
                let _ = done.send(());
            }
        }
    });
    Ok(Recorder { sender })
}

/// Hold the usage folder's lock; `forget` takes the same lock while it rewrites files.
pub fn lock_file(directory: &Path) -> std::io::Result<std::fs::File> {
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(directory.join(".lock"))?;
    file.lock()?;
    Ok(file)
}

fn append(directory: &Path, events: &[Event]) {
    let Ok(_lock) = lock_file(directory) else {
        return;
    };
    let mut open: Option<(String, std::fs::File)> = None;
    for event in events {
        let day = day_of(&event.t).to_owned();
        if open.as_ref().is_none_or(|(current, _)| *current != day) {
            let Ok(file) = OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(directory.join(format!("{day}.jsonl")))
            else {
                continue;
            };
            open = Some((day, file));
        }
        if let (Some((_, file)), Ok(mut line)) = (open.as_mut(), serde_json::to_string(event)) {
            line.push('\n');
            let _ = file.write_all(line.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browsers_are_told_apart_in_the_order_their_agents_claim_each_other() {
        assert_eq!(
            browser_family("Mozilla/5.0 (Macintosh) AppleWebKit/605 Version/17 Safari/605"),
            "Safari"
        );
        assert_eq!(
            browser_family("Mozilla/5.0 ... Chrome/120 Safari/537"),
            "Chrome"
        );
        assert_eq!(
            browser_family("Mozilla/5.0 ... Chrome/120 Safari/537 Edg/120"),
            "Edge"
        );
        assert_eq!(
            browser_family("Mozilla/5.0 ... Chrome/120 Safari/537 OPR/100"),
            "Opera"
        );
        assert_eq!(
            browser_family("Mozilla/5.0 (X11) Gecko/20100101 Firefox/121"),
            "Firefox"
        );
        assert_eq!(browser_family("curl/8.4"), "curl");
        assert_eq!(browser_family("something"), "Other");
    }

    #[test]
    fn automated_clients_are_flagged() {
        for ua in [
            "",
            "Googlebot/2.1",
            "curl/8",
            "python-requests/2",
            "Mozilla HeadlessChrome",
            "Bingbot",
        ] {
            assert!(is_bot(ua), "{ua}");
        }
        assert!(!is_bot(
            "Mozilla/5.0 (Macintosh) AppleWebKit/605 Safari/605"
        ));
    }

    #[test]
    fn downloads_name_their_version_platform_and_role() {
        assert_eq!(
            download_of("/releases/0.0.2-rc-5/rava-0.0.2-rc-5-aarch64-apple-darwin.tar.gz"),
            Some(Download {
                file: "rava-0.0.2-rc-5-aarch64-apple-darwin.tar.gz".into(),
                version: Some("0.0.2-rc-5".into()),
                platform: Some("aarch64-apple-darwin".into()),
                role: "archive".into()
            })
        );
        let checksum =
            download_of("/releases/0.0.2-rc-5/rava-0.0.2-rc-5-aarch64-apple-darwin.tar.gz.sha256")
                .unwrap();
        assert_eq!(
            (checksum.role.as_str(), checksum.version.as_deref()),
            ("checksum", Some("0.0.2-rc-5"))
        );
        assert_eq!(download_of("/install.sh").unwrap().role, "installer");
        assert_eq!(download_of("/releases/notes.txt"), None);
        assert_eq!(download_of("/docs/"), None);
    }

    #[test]
    fn requests_are_classified_and_versions_read_from_addresses() {
        assert_eq!(classify("/_next/static/a.js", None), "asset");
        assert_eq!(
            classify("/docs/1/guides/x/__next.docs.$d$release.__PAGE__.txt", None),
            "asset"
        );
        assert_eq!(classify("/search/", Some("q=list")), "search");
        assert_eq!(classify("/search/", None), "page");
        assert_eq!(classify("/api/versions", None), "api");
        assert_eq!(
            classify("/releases/1/rava-1-aarch64-apple-darwin.tar.gz", None),
            "download"
        );
        assert_eq!(classify("/docs/1/", None), "page");
        assert_eq!(classify("/favicon.ico", None), "other");
        assert_eq!(
            page_version("/docs/0.0.2-rc-5/library/list/").as_deref(),
            Some("0.0.2-rc-5")
        );
        assert_eq!(page_version("/spec/0.0.2/").as_deref(), Some("0.0.2"));
        assert_eq!(page_version("/docs/latest/"), None);
        assert_eq!(page_version("/learn/"), None);
        assert_eq!(day_of("2026-10-11T12:00:00Z"), "2026-10-11");
    }
}
