//! The application: routes, the cookie choice and the middleware that records every request.

use crate::consent::{self, Choice};
use crate::geo::Locate;
use crate::search::{self, Index};
use crate::site::{self, Resolved};
use crate::usage::{self, Event, Recorder};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::SystemTime;
use tower_http::services::ServeDir;

/// What the operator grants the server when it starts (no defaults: each is named).
pub struct Config {
    /// The exported site (the `out` folder of the site build).
    pub site: PathBuf,
    /// Where usage records are written.
    pub usage: PathBuf,
    /// Release archives, served under `/releases/` when given.
    pub releases: Option<PathBuf>,
    /// A request header that carries the client address when the server runs behind a proxy.
    pub forwarded_header: Option<String>,
    /// Mark cookies `Secure` (the site is served over HTTPS).
    pub secure_cookies: bool,
}

#[derive(Default)]
struct Loaded {
    modified: Option<SystemTime>,
    index: Option<Arc<Index>>,
}

pub struct State_ {
    config: Config,
    locator: Box<dyn Locate>,
    recorder: Recorder,
    index: RwLock<Loaded>,
}

type Shared = Arc<State_>;

pub struct App {
    pub router: Router,
    pub recorder: Recorder,
}

const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; form-action 'self'; base-uri 'self'";

pub fn build(config: Config, locator: Box<dyn Locate>) -> std::io::Result<App> {
    let recorder = usage::start(&config.usage)?;
    let releases = config.releases.clone();
    let state: Shared = Arc::new(State_ {
        config,
        locator,
        recorder: recorder.clone(),
        index: RwLock::new(Loaded::default()),
    });
    let mut router = Router::new()
        .route("/api/search", get(api_search))
        .route("/api/versions", get(api_versions))
        .route("/search/", get(search_page))
        .route("/consent/", get(site_files).post(consent_choice));
    if let Some(directory) = releases {
        router = router.nest_service("/releases", ServeDir::new(directory));
    }
    let router = router
        .fallback(site_files)
        .layer(middleware::from_fn_with_state(state.clone(), track))
        .with_state(state);
    Ok(App { router, recorder })
}

fn response(status: StatusCode, content_type: &str, body: Vec<u8>) -> Response {
    let mut response = Response::new(Body::from(body.clone()));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type).expect("a valid content type"),
    );
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(body.len()));
    response
}

fn redirect(status: StatusCode, location: &str) -> Response {
    let mut response = response(status, "text/plain; charset=utf-8", Vec::new());
    response.headers_mut().insert(
        header::LOCATION,
        HeaderValue::from_str(location).unwrap_or_else(|_| HeaderValue::from_static("/")),
    );
    response
}

fn cookie_header(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
}

fn parse_query(query: Option<&str>) -> Vec<(String, String)> {
    form_urlencoded::parse(query.unwrap_or("").as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

fn query_value(query: Option<&str>, name: &str) -> Option<String> {
    parse_query(query)
        .into_iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

impl State_ {
    fn index(&self) -> Option<Arc<Index>> {
        let path = self.config.site.join("search-index.json");
        let modified = std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .ok();
        if let Ok(loaded) = self.index.read()
            && loaded.modified == modified
            && loaded.index.is_some()
        {
            return loaded.index.clone();
        }
        let index = std::fs::read(&path)
            .ok()
            .and_then(|bytes| Index::from_json(&bytes).ok())
            .map(Arc::new);
        if let Ok(mut loaded) = self.index.write() {
            *loaded = Loaded {
                modified,
                index: index.clone(),
            };
        }
        index
    }

    /// The newest release and language, from the `versions.json` the site build wrote.
    fn latest(&self) -> Option<(String, String)> {
        let text = std::fs::read(self.config.site.join("versions.json")).ok()?;
        let value: serde_json::Value = serde_json::from_slice(&text).ok()?;
        Some((
            value["latest"]["release"].as_str()?.to_owned(),
            value["latest"]["language"].as_str()?.to_owned(),
        ))
    }
}

async fn api_search(State(state): State<Shared>, request: Request) -> Response {
    let query = query_value(request.uri().query(), "q").unwrap_or_default();
    let hits = state
        .index()
        .map(|index| index.search(&query, 20))
        .unwrap_or_default();
    let results: Vec<_> = hits.iter().map(|hit| serde_json::json!({ "url": hit.url, "title": hit.title, "section": hit.section, "excerpt": hit.excerpt })).collect();
    response(
        StatusCode::OK,
        "application/json",
        serde_json::to_vec(&serde_json::json!({ "query": query, "results": results }))
            .unwrap_or_default(),
    )
}

async fn api_versions(State(state): State<Shared>) -> Response {
    match std::fs::read(state.config.site.join("versions.json")) {
        Ok(bytes) => response(StatusCode::OK, "application/json", bytes),
        Err(_) => response(StatusCode::NOT_FOUND, "application/json", b"{}".to_vec()),
    }
}

/// The search form, with results under it when a query is given. It works without JavaScript.
async fn search_page(State(state): State<Shared>, request: Request) -> Response {
    let Ok(page) = std::fs::read_to_string(state.config.site.join("search/index.html")) else {
        return not_found(&state, request.headers());
    };
    let query = query_value(request.uri().query(), "q").unwrap_or_default();
    let html = if query.trim().is_empty() {
        page
    } else {
        let hits = state
            .index()
            .map(|index| index.search(&query, 20))
            .unwrap_or_default();
        let results = search::results_html(&query, &hits);
        // The page's empty results element, whose contents React does not hydrate.
        const PLACE: &str = "<div id=\"search-results\"></div>";
        match page.find(PLACE) {
            Some(at) => format!(
                "{}<div id=\"search-results\">{results}</div>{}",
                &page[..at],
                &page[at + PLACE.len()..]
            ),
            None => page,
        }
    };
    html_response(request.headers(), "/search/", StatusCode::OK, html)
}

fn html_response(headers: &HeaderMap, path: &str, status: StatusCode, html: String) -> Response {
    let html = if consent::parse(cookie_header(headers)).choice() == Choice::Unset {
        consent::inject(&html, &consent::banner(path))
    } else {
        html
    };
    let mut response = response(status, "text/html; charset=utf-8", html.into_bytes());
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

fn not_found(state: &State_, headers: &HeaderMap) -> Response {
    match std::fs::read_to_string(state.config.site.join("404.html")) {
        Ok(page) => html_response(headers, "/", StatusCode::NOT_FOUND, page),
        Err(_) => response(
            StatusCode::NOT_FOUND,
            "text/plain; charset=utf-8",
            b"Not found\n".to_vec(),
        ),
    }
}

async fn site_files(State(state): State<Shared>, request: Request) -> Response {
    if request.method() != Method::GET && request.method() != Method::HEAD {
        let mut response = response(
            StatusCode::METHOD_NOT_ALLOWED,
            "text/plain; charset=utf-8",
            b"Method not allowed\n".to_vec(),
        );
        response
            .headers_mut()
            .insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
        return response;
    }
    let path = request.uri().path().to_owned();
    let query = request.uri().query().map(str::to_owned);
    // `latest` is a redirect to the newest release or language (decision 3 of the site design).
    for (prefix, newest) in [("/docs/latest", 0), ("/spec/latest", 1)] {
        if (path == prefix || path.starts_with(&format!("{prefix}/")))
            && let Some((release, language)) = state.latest()
        {
            let version = if newest == 0 { release } else { language };
            let rest = &path[prefix.len()..];
            let section = &prefix[..prefix.len() - "/latest".len()];
            let target = format!(
                "{section}/{version}{}{}",
                if rest.is_empty() { "/" } else { rest },
                query.as_ref().map(|q| format!("?{q}")).unwrap_or_default()
            );
            return redirect(StatusCode::FOUND, &target);
        }
    }
    match site::resolve(&state.config.site, &path) {
        Resolved::File(file) => match tokio::fs::read(&file).await {
            Ok(bytes) => {
                let content_type = site::content_type(&file);
                if content_type.starts_with("text/html") {
                    return html_response(
                        request.headers(),
                        &path,
                        StatusCode::OK,
                        String::from_utf8_lossy(&bytes).into_owned(),
                    );
                }
                let mut response = response(StatusCode::OK, content_type, bytes);
                response.headers_mut().insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static(site::cache_control(&path, content_type)),
                );
                response
            }
            Err(_) => not_found(&state, request.headers()),
        },
        Resolved::Directory => redirect(
            StatusCode::PERMANENT_REDIRECT,
            &format!(
                "{path}/{}",
                query.map(|q| format!("?{q}")).unwrap_or_default()
            ),
        ),
        Resolved::NotFound => not_found(&state, request.headers()),
    }
}

/// `POST /consent/`: remember the reader's choice, and set or clear the identifiers.
async fn consent_choice(State(state): State<Shared>, request: Request) -> Response {
    let secure = state.config.secure_cookies;
    let existing = consent::parse(cookie_header(request.headers()));
    let Ok(body) = to_bytes(request.into_body(), 4096).await else {
        return response(
            StatusCode::PAYLOAD_TOO_LARGE,
            "text/plain; charset=utf-8",
            b"Too large\n".to_vec(),
        );
    };
    let fields: Vec<(String, String)> = form_urlencoded::parse(&body)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let field = |name: &str| {
        fields
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let choice = match field("choice") {
        Some("accept") => Choice::Accepted,
        Some("reject") => Choice::Rejected,
        _ => {
            return response(
                StatusCode::BAD_REQUEST,
                "text/plain; charset=utf-8",
                b"Choose accept or reject\n".to_vec(),
            );
        }
    };
    let mut response = redirect(
        StatusCode::SEE_OTHER,
        &consent::safe_return(field("return").unwrap_or("")),
    );
    let mut cookies = vec![consent::choice_cookie(choice, secure)];
    if choice == Choice::Accepted {
        cookies.push(consent::visitor_cookie(
            &existing.visitor.unwrap_or_else(consent::new_id),
            secure,
        ));
        cookies.push(consent::session_cookie(
            &existing.session.unwrap_or_else(consent::new_id),
            secure,
        ));
    } else {
        cookies.push(consent::expire_cookie(consent::VISITOR, secure));
        cookies.push(consent::expire_cookie(consent::SESSION, secure));
    }
    for cookie in cookies {
        response.headers_mut().append(
            header::SET_COOKIE,
            HeaderValue::from_str(&cookie).expect("a valid cookie"),
        );
    }
    response
}

fn client_address(config: &Config, peer: SocketAddr, headers: &HeaderMap) -> IpAddr {
    config
        .forwarded_header
        .as_deref()
        .and_then(|name| headers.get(name))
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .and_then(|first| first.trim().parse().ok())
        .unwrap_or_else(|| peer.ip())
}

/// Record every request and add the security headers to every response.
async fn track(
    State(state): State<Shared>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    // Everything is read from the request before it is handed on, so no borrow of it lives
    // across the await below.
    let (host, referrer, user_agent, cookies, address, method, path, query) = {
        let headers = request.headers();
        let text = |name: &str| {
            headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        (
            text("host"),
            text("referer"),
            text("user-agent"),
            consent::parse(cookie_header(headers)),
            client_address(&state.config, peer, headers),
            request.method().to_string(),
            request.uri().path().to_owned(),
            request.uri().query().map(str::to_owned),
        )
    };
    let secure = state.config.secure_cookies;

    let mut response = next.run(request).await;

    // Identifiers exist only after Accept; Reject removes any that remain.
    let (mut visitor, mut session) = (None, None);
    match cookies.choice() {
        Choice::Accepted => {
            visitor = cookies.visitor.clone();
            session = cookies.session.clone();
            for (slot, make) in [
                (
                    &mut visitor,
                    consent::visitor_cookie as fn(&str, bool) -> String,
                ),
                (
                    &mut session,
                    consent::session_cookie as fn(&str, bool) -> String,
                ),
            ] {
                if slot.is_none() {
                    let id = consent::new_id();
                    if let Ok(value) = HeaderValue::from_str(&make(&id, secure)) {
                        response.headers_mut().append(header::SET_COOKIE, value);
                        *slot = Some(id);
                    }
                }
            }
        }
        Choice::Rejected => {
            for (name, present) in [
                (consent::VISITOR, cookies.visitor.is_some()),
                (consent::SESSION, cookies.session.is_some()),
            ] {
                if present
                    && let Ok(value) = HeaderValue::from_str(&consent::expire_cookie(name, secure))
                {
                    response.headers_mut().append(header::SET_COOKIE, value);
                }
            }
        }
        Choice::Unset => {}
    }

    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );

    let place = state.locator.locate(address);
    let kind = usage::classify(&path, query.as_deref());
    let ua = user_agent.clone().unwrap_or_default();
    state.recorder.record(Event {
        t: usage::now(),
        addr: address.to_string(),
        method,
        status: response.status().as_u16(),
        bytes: response
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok()),
        host,
        referrer,
        browser: usage::browser_family(&ua).to_owned(),
        bot: usage::is_bot(&ua),
        user_agent,
        country: place.country,
        region: place.region,
        consent: cookies.choice().word().to_owned(),
        visitor,
        session,
        kind: kind.to_owned(),
        version: usage::page_version(&path),
        search: if kind == "search" {
            query_value(query.as_deref(), "q")
        } else {
            None
        },
        download: usage::download_of(&path),
        path,
        query,
    });
    response
}
