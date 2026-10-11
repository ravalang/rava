//! `site-server report`: what the usage files say, as plain text.

use crate::usage::Event;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

pub struct Records {
    pub events: Vec<Event>,
    pub files: usize,
    pub unreadable: usize,
}

pub fn read(directory: &Path) -> std::io::Result<Records> {
    let mut names: Vec<_> = std::fs::read_dir(directory)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .collect();
    names.sort();
    let mut records = Records {
        events: Vec::new(),
        files: names.len(),
        unreadable: 0,
    };
    for name in names {
        for line in std::fs::read_to_string(&name)?
            .lines()
            .filter(|line| !line.trim().is_empty())
        {
            match serde_json::from_str::<Event>(line) {
                Ok(event) => records.events.push(event),
                Err(_) => records.unreadable += 1,
            }
        }
    }
    Ok(records)
}

fn top(out: &mut String, title: &str, counts: HashMap<String, usize>, limit: usize) {
    let mut rows: Vec<_> = counts.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let _ = writeln!(out, "\n{title}");
    if rows.is_empty() {
        let _ = writeln!(out, "  none");
    }
    for (key, count) in rows.into_iter().take(limit) {
        let _ = writeln!(out, "  {count:>7}  {key}");
    }
}

fn count_by<'a>(
    events: impl Iterator<Item = &'a Event>,
    key: impl Fn(&Event) -> Option<String>,
) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for event in events {
        if let Some(key) = key(event) {
            *counts.entry(key).or_insert(0) += 1;
        }
    }
    counts
}

pub fn render(records: &Records) -> String {
    let events = &records.events;
    let mut out = String::new();
    let first = events
        .iter()
        .map(|event| event.t.as_str())
        .min()
        .unwrap_or("-");
    let last = events
        .iter()
        .map(|event| event.t.as_str())
        .max()
        .unwrap_or("-");
    let _ = writeln!(
        out,
        "Rava site usage: {first} to {last} ({} files)",
        records.files
    );
    if records.unreadable > 0 {
        let _ = writeln!(out, "{} unreadable lines were skipped", records.unreadable);
    }
    let kind = |name: &str| events.iter().filter(|event| event.kind == name).count();
    let _ = writeln!(out, "\nRequests          {}", events.len());
    let _ = writeln!(out, "  pages           {}", kind("page"));
    let _ = writeln!(out, "  downloads       {}", kind("download"));
    let _ = writeln!(out, "  searches        {}", kind("search"));
    let _ = writeln!(
        out,
        "  assets and API  {}",
        kind("asset") + kind("api") + kind("other")
    );
    let _ = writeln!(
        out,
        "  failed (>=400)  {}",
        events.iter().filter(|event| event.status >= 400).count()
    );
    let _ = writeln!(
        out,
        "  automated       {}",
        events.iter().filter(|event| event.bot).count()
    );
    let addresses: HashSet<_> = events.iter().map(|event| event.addr.as_str()).collect();
    let visitors: HashSet<_> = events
        .iter()
        .filter_map(|event| event.visitor.as_deref())
        .collect();
    let sessions: HashSet<_> = events
        .iter()
        .filter_map(|event| event.session.as_deref())
        .collect();
    let _ = writeln!(out, "\nAddresses         {}", addresses.len());
    let _ = writeln!(
        out,
        "Visitors          {} (cookies accepted)",
        visitors.len()
    );
    let _ = writeln!(out, "Sessions          {}", sessions.len());
    let choice = |name: &str| events.iter().filter(|event| event.consent == name).count();
    let _ = writeln!(
        out,
        "Requests by cookie choice: accepted {}, rejected {}, none {}",
        choice("accepted"),
        choice("rejected"),
        choice("none")
    );

    let mut per_day: BTreeMap<&str, usize> = BTreeMap::new();
    for event in events.iter().filter(|event| event.kind == "page") {
        *per_day.entry(crate::usage::day_of(&event.t)).or_insert(0) += 1;
    }
    let _ = writeln!(out, "\nPages per day");
    for (day, count) in per_day
        .iter()
        .rev()
        .take(14)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let _ = writeln!(out, "  {day}  {count}");
    }
    let pages = || {
        events
            .iter()
            .filter(|event| event.kind == "page" && event.status == 200)
    };
    top(
        &mut out,
        "Pages",
        count_by(pages(), |event| Some(event.path.clone())),
        20,
    );
    top(
        &mut out,
        "Versions read",
        count_by(pages(), |event| event.version.clone()),
        10,
    );
    top(
        &mut out,
        "Countries",
        count_by(events.iter(), |event| event.country.clone()),
        20,
    );
    top(
        &mut out,
        "Regions",
        count_by(events.iter(), |event| {
            event
                .region
                .clone()
                .map(|region| format!("{region} ({})", event.country.as_deref().unwrap_or("?")))
        }),
        20,
    );
    top(
        &mut out,
        "Downloads",
        count_by(
            events
                .iter()
                .filter(|event| event.kind == "download" && event.status < 400),
            |event| {
                event.download.as_ref().map(|d| {
                    format!(
                        "{} {} {} {}",
                        d.role,
                        d.version.as_deref().unwrap_or("-"),
                        d.platform.as_deref().unwrap_or("-"),
                        d.file
                    )
                })
            },
        ),
        20,
    );
    top(
        &mut out,
        "Search queries",
        count_by(events.iter(), |event| {
            event.search.clone().filter(|query| !query.is_empty())
        }),
        20,
    );
    top(
        &mut out,
        "Errors",
        count_by(events.iter().filter(|event| event.status >= 400), |event| {
            Some(format!("{} {}", event.status, event.path))
        }),
        10,
    );
    top(
        &mut out,
        "Browsers",
        count_by(events.iter().filter(|event| !event.bot), |event| {
            Some(event.browser.clone())
        }),
        10,
    );
    top(
        &mut out,
        "Referrers",
        count_by(events.iter(), |event| {
            event.referrer.as_deref().and_then(host_of)
        }),
        10,
    );
    out
}

fn host_of(referrer: &str) -> Option<String> {
    let rest = referrer.split_once("://")?.1;
    Some(rest.split(['/', '?', '#']).next()?.to_owned()).filter(|host| !host.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, path: &str, status: u16) -> Event {
        Event {
            t: "2026-10-11T10:00:00Z".into(),
            addr: "203.0.113.1".into(),
            method: "GET".into(),
            path: path.into(),
            status,
            kind: kind.into(),
            browser: "Safari".into(),
            consent: "none".into(),
            ..Event::default()
        }
    }

    #[test]
    fn the_report_counts_requests_visitors_countries_downloads_and_searches() {
        let mut a = event("page", "/docs/1/", 200);
        a.country = Some("PT".into());
        a.region = Some("Lisbon".into());
        a.visitor = Some("v1".into());
        a.session = Some("s1".into());
        a.consent = "accepted".into();
        a.version = Some("1".into());
        let mut b = event(
            "download",
            "/releases/1/rava-1-aarch64-apple-darwin.tar.gz",
            200,
        );
        b.download = Some(crate::usage::Download {
            file: "rava-1-aarch64-apple-darwin.tar.gz".into(),
            version: Some("1".into()),
            platform: Some("aarch64-apple-darwin".into()),
            role: "archive".into(),
        });
        let mut c = event("search", "/api/search", 200);
        c.search = Some("reverse list".into());
        let d = event("page", "/missing/", 404);
        let text = render(&Records {
            events: vec![a, b, c, d],
            files: 1,
            unreadable: 0,
        });
        for expected in [
            "Requests          4",
            "pages           2",
            "downloads       1",
            "searches        1",
            "failed (>=400)  1",
            "Visitors          1",
            "PT",
            "Lisbon (PT)",
            "archive 1 aarch64-apple-darwin",
            "reverse list",
            "404 /missing/",
            "accepted 1, rejected 0, none 3",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in\n{text}");
        }
    }

    #[test]
    fn an_empty_report_says_none() {
        let text = render(&Records {
            events: vec![],
            files: 0,
            unreadable: 2,
        });
        assert!(text.contains("2 unreadable lines") && text.contains("none"));
    }

    #[test]
    fn referrers_are_counted_by_host() {
        assert_eq!(
            host_of("https://example.org/a/b?c=d").as_deref(),
            Some("example.org")
        );
        assert_eq!(host_of("nonsense"), None);
    }
}
