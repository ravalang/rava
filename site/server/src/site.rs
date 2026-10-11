//! Static files: safe resolution of a request path inside the site folder, and content types.

use percent_encoding::percent_decode_str;
use std::path::{Path, PathBuf};

/// What a request path names inside the site folder.
#[derive(Debug, PartialEq, Eq)]
pub enum Resolved {
    /// A file to send.
    File(PathBuf),
    /// A directory named without its trailing slash: send the browser to the address with one.
    Directory,
    NotFound,
}

/// Resolve `url_path` (still percent-encoded, without its query) inside `root`. A path with a
/// `..` component, a backslash or a zero byte names nothing, and so does one whose resolved file,
/// after symbolic links, lies outside the folder.
pub fn resolve(root: &Path, url_path: &str) -> Resolved {
    let Ok(decoded) = percent_decode_str(url_path).decode_utf8() else {
        return Resolved::NotFound;
    };
    if decoded.contains('\0') || decoded.contains('\\') || !decoded.starts_with('/') {
        return Resolved::NotFound;
    }
    let mut path = root.to_path_buf();
    for part in decoded.split('/') {
        match part {
            "" | "." => {}
            ".." => return Resolved::NotFound,
            other => path.push(other),
        }
    }
    let wants_directory = decoded.ends_with('/');
    let candidate = if path.is_dir() {
        path.join("index.html")
    } else {
        path.clone()
    };
    if !candidate.is_file() {
        return Resolved::NotFound;
    }
    if path.is_dir() && !wants_directory {
        return Resolved::Directory;
    }
    let (Ok(inside), Ok(base)) = (candidate.canonicalize(), root.canonicalize()) else {
        return Resolved::NotFound;
    };
    if inside.starts_with(base) {
        Resolved::File(candidate)
    } else {
        Resolved::NotFound
    }
}

pub fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
    {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        "sh" => "text/x-shellscript; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "xml" => "application/xml",
        "gz" => "application/gzip",
        _ => "application/octet-stream",
    }
}

/// Files under `/_next/static/` carry a content hash in their names and never change.
pub fn cache_control(url_path: &str, content_type: &str) -> &'static str {
    if url_path.starts_with("/_next/static/") {
        "public, max-age=31536000, immutable"
    } else if content_type.starts_with("text/html")
        || url_path.ends_with(".json")
        || url_path.ends_with(".sh")
    {
        "no-cache"
    } else {
        "public, max-age=3600"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn site() -> (tempdir::Dir, PathBuf) {
        let dir = tempdir::Dir::new();
        let root = dir.path().join("site");
        fs::create_dir_all(root.join("docs/1")).unwrap();
        fs::write(root.join("index.html"), "home").unwrap();
        fs::write(root.join("docs/1/index.html"), "docs").unwrap();
        fs::write(root.join("robots.txt"), "x").unwrap();
        fs::write(dir.path().join("secret"), "s").unwrap();
        (dir, root)
    }

    mod tempdir {
        use std::path::{Path, PathBuf};
        pub struct Dir(PathBuf);
        impl Dir {
            pub fn new() -> Dir {
                let mut bytes = [0u8; 8];
                getrandom::fill(&mut bytes).unwrap();
                let name: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                let path = std::env::temp_dir().join(format!("site-server-test-{name}"));
                std::fs::create_dir_all(&path).unwrap();
                Dir(path)
            }
            pub fn path(&self) -> &Path {
                &self.0
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn directories_resolve_to_their_index_and_files_to_themselves() {
        let (_dir, root) = site();
        assert_eq!(resolve(&root, "/"), Resolved::File(root.join("index.html")));
        assert_eq!(
            resolve(&root, "/docs/1/"),
            Resolved::File(root.join("docs/1/index.html"))
        );
        assert_eq!(
            resolve(&root, "/robots.txt"),
            Resolved::File(root.join("robots.txt"))
        );
        assert_eq!(resolve(&root, "/docs/1"), Resolved::Directory);
        assert_eq!(resolve(&root, "/missing/"), Resolved::NotFound);
    }

    #[test]
    fn paths_that_climb_out_of_the_site_name_nothing() {
        let (_dir, root) = site();
        for path in [
            "/../secret",
            "/docs/../../secret",
            "/%2e%2e/secret",
            "/docs/%2E%2E/%2E%2E/secret",
            "\\secret",
            "/a\\b",
            "/%00",
            "/%ff",
        ] {
            assert_eq!(resolve(&root, path), Resolved::NotFound, "{path}");
        }
    }

    #[test]
    fn a_symbolic_link_out_of_the_site_is_refused() {
        let (dir, root) = site();
        std::os::unix::fs::symlink(dir.path().join("secret"), root.join("leak.txt")).unwrap();
        assert_eq!(resolve(&root, "/leak.txt"), Resolved::NotFound);
    }

    #[test]
    fn cache_headers_follow_the_kind_of_file() {
        assert_eq!(
            cache_control("/_next/static/a.js", "text/javascript"),
            "public, max-age=31536000, immutable"
        );
        assert_eq!(
            cache_control("/docs/", "text/html; charset=utf-8"),
            "no-cache"
        );
        assert_eq!(
            cache_control("/versions.json", "application/json"),
            "no-cache"
        );
        assert_eq!(
            cache_control("/logo.png", "image/png"),
            "public, max-age=3600"
        );
    }
}
