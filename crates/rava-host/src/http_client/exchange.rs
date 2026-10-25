//! Redirects and cookie state compose explicitly around the single-attempt transport.
use super::{
    cookies::{CookieContext, CookieJar},
    *,
};
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub struct ExchangeOptions {
    pub follow_redirects: bool,
    pub maximum_hops: usize,
    pub maximum_bytes: usize,
    pub allow_downgrade: bool,
    pub cross_origin_headers: Vec<String>,
    pub cookies: Option<CookieJar>,
    pub cookie_context: Option<CookieContext>,
    pub decompress: bool,
}
impl Default for ExchangeOptions {
    fn default() -> Self {
        Self {
            follow_redirects: false,
            maximum_hops: 10,
            maximum_bytes: 16 << 20,
            allow_downgrade: false,
            cross_origin_headers: Vec::new(),
            cookies: None,
            cookie_context: None,
            decompress: true,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedirectHop {
    pub status: u16,
    pub from: String,
    pub destination: String,
    pub wire: WireMetadata,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exchange {
    pub response: Option<HttpResponse>,
    pub wire: WireMetadata,
    pub hops: Vec<RedirectHop>,
    pub cookies: Option<CookieJar>,
    pub ignored_cookies: usize,
    pub evicted_cookies: usize,
    pub received_bytes: usize,
    pub commitment: Commitment,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExchangeIssue {
    Transport(HttpIssue),
    InvalidOptions,
    MissingLocation,
    InvalidLocation,
    RedirectLoop,
    HopLimit,
    DowngradeRefused,
    ByteLimit,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExchangeFailure {
    pub issue: ExchangeIssue,
    pub progress: Exchange,
}
impl Host {
    // Both branches return the same bounded progress value; boxing only the error
    // adds an allocation without reducing the size of the overall result.
    #[allow(clippy::result_large_err)]
    pub fn http_exchange(
        &self,
        grant: Grant,
        mut request: HttpRequest,
        options: ExchangeOptions,
        deadline: Instant,
        cancellation: Cancellation,
    ) -> Result<Exchange, ExchangeFailure> {
        let mut progress = Exchange {
            response: None,
            wire: WireMetadata::default(),
            hops: Vec::new(),
            cookies: options.cookies,
            ignored_cookies: 0,
            evicted_cookies: 0,
            received_bytes: 0,
            commitment: Commitment::NotSubmitted,
        };
        macro_rules! fail {
            ($issue:expr) => {
                return Err(ExchangeFailure {
                    issue: $issue,
                    progress,
                })
            };
        }
        if options.maximum_bytes == 0
            || options
                .cross_origin_headers
                .iter()
                .any(|h| http::HeaderName::from_bytes(h.as_bytes()).is_err())
            || options.cookie_context.as_ref().is_some_and(|c| {
                url::Url::parse(&c.site).ok().is_none_or(|u| {
                    !matches!(u.scheme(), "http" | "https")
                        || u.host().is_none()
                        || !u.username().is_empty()
                        || u.password().is_some()
                })
            })
        {
            fail!(ExchangeIssue::InvalidOptions);
        }
        let mut seen = BTreeSet::new();
        loop {
            // plan() in the transport remains the authority; parsing here only supplies
            // protocol state and redirect identity and never admits a destination.
            let mut current = match url::Url::parse(&request.url) {
                Ok(u) => u,
                Err(_) => fail!(ExchangeIssue::Transport(HttpIssue::Denied)),
            };
            current.set_fragment(None);
            let key = format!("{:?} {}", request.method, current);
            if !seen.insert(key) {
                fail!(ExchangeIssue::RedirectLoop);
            }
            let mut outgoing = request.clone();
            if let Some(jar) = &mut progress.cookies
                && let Some(value) = jar.header(
                    &current,
                    request.method,
                    options.cookie_context.as_ref(),
                    protocol_time(),
                )
            {
                let mut cookie = outgoing
                    .headers
                    .iter()
                    .filter(|(n, _)| n.eq_ignore_ascii_case("cookie"))
                    .map(|(_, v)| v.clone())
                    .collect::<Vec<_>>();
                cookie.push(value.into_bytes());
                outgoing
                    .headers
                    .retain(|(n, _)| !n.eq_ignore_ascii_case("cookie"));
                outgoing
                    .headers
                    .push(("cookie".into(), cookie.join(&b"; "[..])));
            }
            let remaining = options
                .maximum_bytes
                .saturating_sub(progress.received_bytes);
            if remaining == 0 {
                fail!(ExchangeIssue::ByteLimit);
            }
            let (response, wire) = match self.http_send_detailed(
                grant,
                outgoing,
                deadline,
                cancellation.clone(),
                Some(remaining),
                Some(options.decompress),
            ) {
                Ok(result) => result,
                Err(failure) => {
                    if failure.commitment == Commitment::Unknown {
                        progress.commitment = Commitment::Unknown;
                    }
                    fail!(ExchangeIssue::Transport(failure.issue));
                }
            };
            progress.commitment = Commitment::Unknown;
            progress.received_bytes = progress
                .received_bytes
                .saturating_add(response.body.len())
                .saturating_add(header_bytes(&response.headers));
            if let Some(jar) = &mut progress.cookies {
                let changes = jar.receive(&current, &response.headers, protocol_time());
                progress.ignored_cookies += changes.ignored;
                progress.evicted_cookies += changes.evicted;
            }
            progress.wire = wire.clone();
            progress.response = Some(response);
            let response = progress.response.as_ref().unwrap();
            if !options.follow_redirects || !matches!(response.status, 301 | 302 | 303 | 307 | 308)
            {
                return Ok(progress);
            }
            if progress.hops.len() >= options.maximum_hops {
                fail!(ExchangeIssue::HopLimit);
            }
            let locations = response
                .headers
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case("location"))
                .collect::<Vec<_>>();
            if locations.is_empty() {
                fail!(ExchangeIssue::MissingLocation);
            }
            if locations.len() != 1 {
                fail!(ExchangeIssue::InvalidLocation);
            }
            let location = match std::str::from_utf8(&locations[0].1) {
                Ok(s) if !s.trim().is_empty() && !s.chars().any(char::is_control) => s.trim(),
                _ => fail!(ExchangeIssue::InvalidLocation),
            };
            let mut destination = match current.join(location) {
                Ok(u)
                    if matches!(u.scheme(), "http" | "https")
                        && u.host().is_some()
                        && u.username().is_empty()
                        && u.password().is_none() =>
                {
                    u
                }
                _ => fail!(ExchangeIssue::InvalidLocation),
            };
            destination.set_fragment(None);
            if current.scheme() == "https"
                && destination.scheme() == "http"
                && !options.allow_downgrade
            {
                fail!(ExchangeIssue::DowngradeRefused);
            }
            let status = response.status;
            progress.hops.push(RedirectHop {
                status,
                from: current.to_string(),
                destination: destination.to_string(),
                wire,
            });
            if current.origin() != destination.origin() {
                request.headers.retain(|(name, _)| {
                    !name.eq_ignore_ascii_case("authorization")
                        && !name.eq_ignore_ascii_case("cookie")
                        && options
                            .cross_origin_headers
                            .iter()
                            .any(|h| h.eq_ignore_ascii_case(name))
                });
            }
            if (matches!(status, 301 | 302) && request.method == Method::Post)
                || (status == 303 && request.method != Method::Head)
            {
                request.method = Method::Get;
                request.body.clear();
                request.headers.retain(|(name, _)| {
                    ![
                        "content-type",
                        "content-encoding",
                        "content-language",
                        "content-location",
                        "digest",
                    ]
                    .iter()
                    .any(|h| name.eq_ignore_ascii_case(h))
                });
            }
            request.url = destination.to_string();
        }
    }
}
pub(super) fn header_bytes(headers: &[(String, Vec<u8>)]) -> usize {
    headers.iter().fold(0usize, |n, (k, v)| {
        n.saturating_add(k.len())
            .saturating_add(v.len())
            .saturating_add(4)
    })
}
fn protocol_time() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|t| t.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}
