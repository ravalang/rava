//! Explicit immutable cookie state. Protocol time enters only at a network operation.
use publicsuffix::Psl;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::OnceLock};
use url::Url;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CookieLimits {
    pub cookies: usize,
    pub per_domain: usize,
    pub cookie_bytes: usize,
    pub jar_bytes: usize,
}
impl Default for CookieLimits {
    fn default() -> Self {
        Self {
            cookies: 300,
            per_domain: 50,
            cookie_bytes: 4096,
            jar_bytes: 1 << 20,
        }
    }
}
impl CookieLimits {
    fn valid(&self) -> bool {
        self.cookies > 0 && self.per_domain > 0 && self.cookie_bytes > 0 && self.jar_bytes > 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    value: String,
    domain: String,
    path: String,
    host_only: bool,
    secure: bool,
    http_only: bool,
    same_site: Option<String>,
    expires: Option<i64>,
    created: (i64, u64),
    accessed: (i64, u64),
    updated: (i64, u64),
    // A deletion participates in an explicit merge, within the same jar limits.
    deleted: bool,
}
impl Entry {
    fn key(&self) -> (&str, &str, &str) {
        (&self.domain, &self.path, &self.name)
    }
    fn bytes(&self) -> usize {
        self.name
            .len()
            .saturating_add(self.value.len())
            .saturating_add(self.domain.len())
            .saturating_add(self.path.len())
            .saturating_add(128)
    }
    fn valid(&self) -> bool {
        token(&self.name)
            && value(&self.value)
            && self.path.starts_with('/')
            && !self.path.bytes().any(|b| b < 0x20 || b == 0x7f)
            && canonical_domain(&self.domain).as_deref() == Some(&self.domain)
            && (self.host_only || !public_suffix(&self.domain))
            && (!self.name.starts_with("__Secure-") || self.secure)
            && (!self.name.starts_with("__Host-")
                || (self.secure && self.host_only && self.path == "/"))
            && self
                .same_site
                .as_deref()
                .is_none_or(|s| matches!(s, "Strict" | "Lax" | "None"))
            && (self.same_site.as_deref() != Some("None") || self.secure)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CookieJar {
    version: u32,
    pub limits: CookieLimits,
    sequence: u64,
    entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookieContext {
    pub site: String,
    pub navigation: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CookieChanges {
    pub ignored: usize,
    pub evicted: usize,
}

impl CookieJar {
    pub fn new(limits: CookieLimits) -> Option<Self> {
        limits.valid().then_some(Self {
            version: 1,
            limits,
            sequence: 0,
            entries: Vec::new(),
        })
    }
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("cookie state serializes")
    }
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let jar: Self = serde_json::from_slice(bytes).ok()?;
        if jar.version != 1 || !jar.limits.valid() || jar.entries.len() > jar.limits.cookies {
            return None;
        }
        let mut keys = std::collections::BTreeSet::new();
        let mut counts = BTreeMap::new();
        let mut size = 0usize;
        for entry in &jar.entries {
            size = size.checked_add(entry.bytes())?;
            let count = counts.entry(&entry.domain).or_insert(0usize);
            *count += 1;
            if !entry.valid()
                || entry.bytes() > jar.limits.cookie_bytes
                || size > jar.limits.jar_bytes
                || *count > jar.limits.per_domain
                || !keys.insert(entry.key())
                || [entry.created.1, entry.accessed.1, entry.updated.1]
                    .iter()
                    .any(|n| *n > jar.sequence)
            {
                return None;
            }
        }
        Some(jar)
    }
    fn stamp(&mut self, now: i64) -> (i64, u64) {
        self.sequence = self.sequence.saturating_add(1);
        (now, self.sequence)
    }
    /// Independent snapshots join commutatively. Newer updates win; exact timestamp ties
    /// use the serialized entry, so argument order cannot change the result.
    pub fn merge(&self, other: &Self) -> Self {
        let mut jar = Self {
            version: 1,
            limits: CookieLimits {
                cookies: self.limits.cookies.min(other.limits.cookies),
                per_domain: self.limits.per_domain.min(other.limits.per_domain),
                cookie_bytes: self.limits.cookie_bytes.min(other.limits.cookie_bytes),
                jar_bytes: self.limits.jar_bytes.min(other.limits.jar_bytes),
            },
            sequence: self.sequence.max(other.sequence),
            entries: Vec::new(),
        };
        let mut entries = BTreeMap::<(String, String, String), Entry>::new();
        for entry in self.entries.iter().chain(other.entries.iter()) {
            if entry.bytes() > jar.limits.cookie_bytes {
                continue;
            }
            let key = (entry.domain.clone(), entry.path.clone(), entry.name.clone());
            let choose = entries.get(&key).is_none_or(|old| {
                (entry.updated, serde_json::to_vec(entry).unwrap())
                    > (old.updated, serde_json::to_vec(old).unwrap())
            });
            if choose {
                entries.insert(key, entry.clone());
            }
        }
        jar.entries = entries.into_values().collect();
        jar.evict();
        jar
    }
    pub fn receive(&mut self, url: &Url, headers: &[(String, Vec<u8>)], now: i64) -> CookieChanges {
        let mut changes = CookieChanges::default();
        for (_, raw) in headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie"))
        {
            if !self.receive_one(url, raw, now) {
                changes.ignored += 1;
            }
        }
        changes.evicted = self.evict();
        changes
    }
    fn receive_one(&mut self, url: &Url, raw: &[u8], now: i64) -> bool {
        if raw.len() > self.limits.cookie_bytes {
            return false;
        }
        let Ok(text) = std::str::from_utf8(raw) else {
            return false;
        };
        if text.bytes().any(|b| b < 0x20 || b == 0x7f) {
            return false;
        }
        let Ok(parsed) = cookie::Cookie::parse(text) else {
            return false;
        };
        let Some(host) = url
            .host_str()
            .map(|h| h.trim_matches(['[', ']']).to_ascii_lowercase())
        else {
            return false;
        };
        let secure = parsed.secure().unwrap_or(false);
        if secure && url.scheme() != "https" {
            return false;
        }
        let (domain, host_only) = match parsed.domain() {
            None => (host.clone(), true),
            Some(raw) => {
                let Some(domain) = canonical_domain(raw.trim_start_matches('.')) else {
                    return false;
                };
                if !domain_matches(&host, &domain) || host.parse::<std::net::IpAddr>().is_ok() {
                    return false;
                }
                if public_suffix(&domain) {
                    if domain != host {
                        return false;
                    }
                    (host.clone(), true)
                } else {
                    (domain, false)
                }
            }
        };
        let path = parsed
            .path()
            .filter(|p| p.starts_with('/'))
            .map(str::to_owned)
            .unwrap_or_else(|| default_path(url.path()));
        let same_site = parsed.same_site().map(|s| s.to_string());
        let expires = parsed
            .max_age()
            .map(|age| {
                if age.whole_seconds() <= 0 {
                    now.saturating_sub(1)
                } else {
                    now.saturating_add(age.whole_seconds())
                }
            })
            .or_else(|| {
                parsed
                    .expires_datetime()
                    .map(|expiry| expiry.unix_timestamp())
            });
        let stamp = self.stamp(now);
        let mut entry = Entry {
            name: parsed.name().into(),
            value: parsed.value_trimmed().into(),
            domain,
            path,
            host_only,
            secure,
            http_only: parsed.http_only().unwrap_or(false),
            same_site,
            expires,
            created: stamp,
            accessed: stamp,
            updated: stamp,
            deleted: expires.is_some_and(|at| at <= now),
        };
        if !entry.valid() || entry.bytes() > self.limits.cookie_bytes {
            return false;
        }
        // Insecure responses cannot shadow a secure cookie at an overlapping scope.
        if url.scheme() != "https"
            && self.entries.iter().any(|old| {
                old.secure
                    && old.name == entry.name
                    && (domain_matches(&entry.domain, &old.domain)
                        || domain_matches(&old.domain, &entry.domain))
                    && path_matches(&entry.path, &old.path)
            })
        {
            return false;
        }
        if let Some(at) = self.entries.iter().position(|old| old.key() == entry.key()) {
            entry.created = self.entries[at].created;
            self.entries.remove(at);
        }
        if entry.deleted {
            entry.value.clear();
        }
        self.entries.push(entry);
        true
    }
    pub fn header(
        &mut self,
        url: &Url,
        method: super::Method,
        context: Option<&CookieContext>,
        now: i64,
    ) -> Option<String> {
        let host = url
            .host_str()?
            .trim_matches(['[', ']'])
            .to_ascii_lowercase();
        let same_site = context
            .and_then(|c| Url::parse(&c.site).ok())
            .is_none_or(|site| site_key(&site) == site_key(url));
        let navigation = context.is_some_and(|c| c.navigation)
            && matches!(
                method,
                super::Method::Get | super::Method::Head | super::Method::Options
            );
        let stamp = self.stamp(now);
        let mut selected = Vec::new();
        for entry in &mut self.entries {
            if entry.deleted
                || entry.expires.is_some_and(|at| at <= now)
                || (entry.secure && url.scheme() != "https")
                || !(if entry.host_only {
                    host == entry.domain
                } else {
                    domain_matches(&host, &entry.domain)
                })
                || !path_matches(url.path(), &entry.path)
            {
                continue;
            }
            if context.is_some()
                && !same_site
                && match entry.same_site.as_deref() {
                    Some("None") => false,
                    Some("Strict") => true,
                    _ => !navigation,
                }
            {
                continue;
            }
            entry.accessed = stamp;
            selected.push(entry);
        }
        selected.sort_by(|a, b| {
            (std::cmp::Reverse(a.path.len()), a.created, a.key()).cmp(&(
                std::cmp::Reverse(b.path.len()),
                b.created,
                b.key(),
            ))
        });
        (!selected.is_empty()).then(|| {
            selected
                .iter()
                .map(|e| format!("{}={}", e.name, e.value))
                .collect::<Vec<_>>()
                .join("; ")
        })
    }
    fn evict(&mut self) -> usize {
        let before = self.entries.len();
        // Sort in eviction order once; deleting the first offender is deterministic.
        self.entries.sort_by(|a, b| {
            (a.accessed, a.created, a.key()).cmp(&(b.accessed, b.created, b.key()))
        });
        let mut counts = BTreeMap::new();
        let mut size = 0usize;
        for entry in &self.entries {
            *counts.entry(entry.domain.clone()).or_insert(0usize) += 1;
            size = size.saturating_add(entry.bytes());
        }
        let mut at = 0;
        while at < self.entries.len() {
            let entry = &self.entries[at];
            if self.entries.len() > self.limits.cookies
                || size > self.limits.jar_bytes
                || counts[&entry.domain] > self.limits.per_domain
            {
                size = size.saturating_sub(entry.bytes());
                *counts.get_mut(&entry.domain).unwrap() -= 1;
                self.entries.remove(at);
            } else {
                at += 1;
            }
        }
        self.entries.sort_by(|a, b| a.key().cmp(&b.key()));
        before - self.entries.len()
    }
}

fn suffixes() -> &'static publicsuffix::List {
    static LIST: OnceLock<publicsuffix::List> = OnceLock::new();
    LIST.get_or_init(|| {
        publicsuffix::List::from_bytes(include_bytes!(
            "../../../../stdlib/http/public_suffix_list.dat"
        ))
        .expect("pinned public suffix list")
    })
}
fn public_suffix(domain: &str) -> bool {
    suffixes()
        .suffix(domain.as_bytes())
        .is_none_or(|s| s.as_bytes() == domain.as_bytes())
}
fn canonical_domain(domain: &str) -> Option<String> {
    if let Ok(address) = domain.parse::<std::net::IpAddr>() {
        return Some(address.to_string());
    }
    if domain.is_empty() || domain.ends_with('.') || domain.contains(['/', ':', '@', '[', ']']) {
        return None;
    }
    match url::Host::parse(domain).ok()? {
        url::Host::Domain(d) => Some(d),
        url::Host::Ipv4(ip) => Some(ip.to_string()),
        _ => None,
    }
}
fn site_key(url: &Url) -> (String, String) {
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let site = suffixes()
        .domain(host.as_bytes())
        .map(|d| String::from_utf8_lossy(d.as_bytes()).into_owned())
        .unwrap_or(host);
    (url.scheme().into(), site)
}
fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}
fn path_matches(path: &str, scope: &str) -> bool {
    path == scope
        || path
            .strip_prefix(scope)
            .is_some_and(|tail| scope.ends_with('/') || tail.starts_with('/'))
}
fn default_path(path: &str) -> String {
    path.rsplit_once('/')
        .map(|(head, _)| if head.is_empty() { "/" } else { head })
        .unwrap_or("/")
        .into()
}
fn token(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}
fn value(value: &str) -> bool {
    value
        .bytes()
        .all(|b| matches!(b, 0x21 | 0x23..=0x2b | 0x2d..=0x3a | 0x3c..=0x5b | 0x5d..=0x7e))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn jar() -> CookieJar {
        CookieJar::new(CookieLimits::default()).unwrap()
    }
    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }
    fn put(jar: &mut CookieJar, origin: &str, cookie: &str, now: i64) -> CookieChanges {
        jar.receive(
            &url(origin),
            &[("set-cookie".into(), cookie.as_bytes().to_vec())],
            now,
        )
    }
    #[test]
    fn domain_path_suffix_and_prefix_boundaries() {
        let mut jar = jar();
        assert_eq!(
            put(
                &mut jar,
                "https://a.example.com/a/start",
                "x=1; Domain=example.com; Path=/a; Secure; HttpOnly",
                10
            )
            .ignored,
            0
        );
        assert!(
            jar.header(
                &url("http://a.example.com/a"),
                super::super::Method::Get,
                None,
                11
            )
            .is_none()
        );
        assert!(
            jar.header(
                &url("https://badexample.com/a"),
                super::super::Method::Get,
                None,
                11
            )
            .is_none()
        );
        assert!(
            jar.header(
                &url("https://a.example.com/ab"),
                super::super::Method::Get,
                None,
                11
            )
            .is_none()
        );
        assert_eq!(
            jar.header(
                &url("https://b.example.com/a/z"),
                super::super::Method::Get,
                None,
                11
            ),
            Some("x=1".into())
        );
        for cookie in [
            "x=2; Domain=com",
            "x=2; Domain=other.com",
            "__Host-x=1; Secure; Domain=example.com",
            "__Secure-x=1",
            "x=2; SameSite=None",
        ] {
            assert_eq!(
                put(&mut jar, "https://a.example.com/a", cookie, 12).ignored,
                1,
                "{cookie}"
            );
        }
        assert_eq!(
            put(
                &mut jar,
                "http://a.example.com/a",
                "x=bad; Domain=example.com; Path=/a",
                13
            )
            .ignored,
            1
        );
        assert_eq!(CookieJar::decode(&jar.encode()), Some(jar));
    }
    #[test]
    fn expiry_deletion_merge_and_deterministic_eviction() {
        let mut left = jar();
        put(&mut left, "https://example.com/", "x=1; Max-Age=5", 10);
        let mut right = left.clone();
        put(&mut right, "https://example.com/", "x=; Max-Age=0", 12);
        assert_eq!(left.merge(&right), right.merge(&left));
        assert!(
            left.merge(&right)
                .header(
                    &url("https://example.com/"),
                    super::super::Method::Get,
                    None,
                    13
                )
                .is_none()
        );
        assert!(
            left.header(
                &url("https://example.com/"),
                super::super::Method::Get,
                None,
                16
            )
            .is_none()
        );
        let mut bounded = CookieJar::new(CookieLimits {
            cookies: 2,
            per_domain: 1,
            ..CookieLimits::default()
        })
        .unwrap();
        put(&mut bounded, "https://example.com/", "a=1", 1);
        assert_eq!(
            put(&mut bounded, "https://example.com/", "b=2", 2).evicted,
            1
        );
        assert_eq!(
            bounded.header(
                &url("https://example.com/"),
                super::super::Method::Get,
                None,
                3
            ),
            Some("b=2".into())
        );
    }
    #[test]
    fn browser_context_is_explicit_and_schemeful() {
        let mut jar = jar();
        put(&mut jar, "https://example.com/", "s=1; SameSite=Strict", 1);
        let context = CookieContext {
            site: "https://other.com/".into(),
            navigation: true,
        };
        assert!(
            jar.header(
                &url("https://example.com/"),
                super::super::Method::Get,
                Some(&context),
                2
            )
            .is_none()
        );
        assert_eq!(
            jar.header(
                &url("https://example.com/"),
                super::super::Method::Get,
                None,
                2
            ),
            Some("s=1".into())
        );
    }
}
