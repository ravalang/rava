//! `site-server forget`: remove the records of one address or one visitor identifier, on request.

use crate::usage::lock_file;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::net::IpAddr;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub files: usize,
    pub removed: usize,
}

fn same_address(a: &str, b: &str) -> bool {
    match (a.parse::<IpAddr>(), b.parse::<IpAddr>()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

pub fn forget(
    directory: &Path,
    address: Option<&str>,
    visitor: Option<&str>,
) -> std::io::Result<Outcome> {
    // The writer takes the same lock around each batch, so a line is never lost to a rewrite.
    let _lock = lock_file(directory)?;
    let mut outcome = Outcome {
        files: 0,
        removed: 0,
    };
    let mut names: Vec<_> = std::fs::read_dir(directory)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .collect();
    names.sort();
    for name in names {
        let text = std::fs::read_to_string(&name)?;
        let mut kept = String::new();
        let mut removed = 0;
        for line in text.lines() {
            let matches = serde_json::from_str::<serde_json::Value>(line).is_ok_and(|value| {
                address.is_some_and(|wanted| {
                    value["addr"]
                        .as_str()
                        .is_some_and(|found| same_address(found, wanted))
                }) || visitor.is_some_and(|wanted| value["visitor"].as_str() == Some(wanted))
            });
            if matches {
                removed += 1;
            } else {
                kept.push_str(line);
                kept.push('\n');
            }
        }
        if removed == 0 {
            continue;
        }
        let temporary = name.with_extension("jsonl.tmp");
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(kept.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&temporary, &name)?;
        outcome.files += 1;
        outcome.removed += removed;
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> std::path::PathBuf {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes).unwrap();
        let name: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let path = std::env::temp_dir().join(format!("site-server-forget-{name}"));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn records_of_an_address_or_a_visitor_are_removed_and_others_kept() {
        let dir = folder();
        std::fs::write(
            dir.join("2026-10-10.jsonl"),
            "{\"addr\":\"203.0.113.1\",\"visitor\":null}\n{\"addr\":\"2001:db8:0:0:0:0:0:1\",\"visitor\":\"v1\"}\n{\"addr\":\"198.51.100.2\",\"visitor\":\"v2\"}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("2026-10-11.jsonl"),
            "{\"addr\":\"203.0.113.1\"}\n{\"addr\":\"198.51.100.3\"}\n",
        )
        .unwrap();
        assert_eq!(
            forget(&dir, Some("203.0.113.1"), None).unwrap(),
            Outcome {
                files: 2,
                removed: 2
            }
        );
        assert_eq!(
            forget(&dir, Some("2001:db8::1"), None).unwrap(),
            Outcome {
                files: 1,
                removed: 1
            }
        );
        assert_eq!(
            forget(&dir, None, Some("v2")).unwrap(),
            Outcome {
                files: 1,
                removed: 1
            }
        );
        assert_eq!(
            forget(&dir, Some("192.0.2.9"), None).unwrap(),
            Outcome {
                files: 0,
                removed: 0
            }
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("2026-10-11.jsonl")).unwrap(),
            "{\"addr\":\"198.51.100.3\"}\n"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
