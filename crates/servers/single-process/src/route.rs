// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a request path is: a static file, a PHP script (with the
//! `PATH_INFO` after it, as nginx's `fastcgi_split_path_info
//! ^(.+\.php)(/.+)$` splits it), the front controller, or nothing.

use std::path::{Path, PathBuf};

/// Where a request goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A file served as it is.
    Static(PathBuf),
    /// A script run by a PHP thread.
    Script {
        /// `SCRIPT_FILENAME`.
        filename: PathBuf,
        /// `SCRIPT_NAME`: the script's path under the document root.
        name: String,
        /// `PATH_INFO`: what follows the script in the path, if anything.
        path_info: Option<String>,
    },
    /// 404.
    NotFound,
    /// 400: a path that does not decode or leaves the document root.
    BadRequest,
}

/// `%XX` decoding of a request path; `None` for an invalid escape, a NUL
/// or a result that is not UTF-8.
pub fn percent_decode(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    if out.contains(&0) {
        return None;
    }
    String::from_utf8(out).ok()
}

/// The path's segments, without empty ones and `.`; `None` when `..`
/// would climb out of the document root.
fn segments(path: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            s => out.push(s),
        }
    }
    Some(out)
}

/// Whether `name` is a PHP script by its extension.
fn is_php(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("php"))
}

/// Resolves the decoded request path `path` under `root`. A directory
/// takes its `index.php`, then its `index.html`; a path that is no file
/// takes `front_controller` when that exists.
pub fn resolve(root: &Path, path: &str, front_controller: Option<&str>) -> Target {
    let Some(segs) = segments(path) else {
        return Target::BadRequest;
    };
    let mut fs = root.to_path_buf();
    for (i, seg) in segs.iter().enumerate() {
        fs.push(seg);
        if is_php(seg) && fs.is_file() {
            let rest = &segs[i + 1..];
            return Target::Script {
                filename: fs,
                name: format!("/{}", segs[..=i].join("/")),
                path_info: (!rest.is_empty()).then(|| format!("/{}", rest.join("/"))),
            };
        }
    }
    // One `stat` tells a file from a directory.
    let meta = fs.metadata().ok();
    if meta.as_ref().is_some_and(std::fs::Metadata::is_file) {
        return Target::Static(fs);
    }
    if meta.as_ref().is_some_and(std::fs::Metadata::is_dir) {
        for index in ["index.php", "index.html"] {
            let candidate = fs.join(index);
            if candidate.is_file() {
                let mut name = format!("/{}", segs.join("/"));
                if !name.ends_with('/') {
                    name.push('/');
                }
                name.push_str(index);
                return if is_php(index) {
                    Target::Script {
                        filename: candidate,
                        name,
                        path_info: None,
                    }
                } else {
                    Target::Static(candidate)
                };
            }
        }
    }
    match front_controller {
        Some(fc) if root.join(fc).is_file() => Target::Script {
            filename: root.join(fc),
            name: format!("/{}", fc.trim_start_matches('/')),
            path_info: None,
        },
        _ => Target::NotFound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("php-server-route-{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("blog/assets"));
        for (f, body) in [
            ("index.php", "<?php"),
            ("info.php", "<?php"),
            ("blog/index.html", "hi"),
            ("blog/assets/app.css", "body{}"),
        ] {
            std::fs::write(dir.join(f), body).unwrap();
        }
        dir
    }

    #[test]
    fn paths_resolve_as_an_nginx_php_site_does() {
        let root = tree();
        let script = |name: &str, path_info: Option<&str>| Target::Script {
            filename: root.join(name.trim_start_matches('/')),
            name: name.to_string(),
            path_info: path_info.map(str::to_string),
        };
        assert_eq!(
            resolve(&root, "/info.php", Some("index.php")),
            script("/info.php", None)
        );
        assert_eq!(
            resolve(&root, "/info.php/a/b", Some("index.php")),
            script("/info.php", Some("/a/b"))
        );
        assert_eq!(
            resolve(&root, "/", Some("index.php")),
            script("/index.php", None)
        );
        assert_eq!(
            resolve(&root, "/blog/assets/app.css", None),
            Target::Static(root.join("blog/assets/app.css"))
        );
        assert_eq!(
            resolve(&root, "/blog/", None),
            Target::Static(root.join("blog/index.html"))
        );
        assert_eq!(
            resolve(&root, "/2024/hello-world", Some("index.php")),
            script("/index.php", None)
        );
        assert_eq!(resolve(&root, "/2024/hello-world", None), Target::NotFound);
        assert_eq!(resolve(&root, "/../etc/passwd", None), Target::BadRequest);
        assert_eq!(
            resolve(&root, "/blog/../info.php", None),
            script("/info.php", None)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn escapes_decode() {
        assert_eq!(percent_decode("/a%20b").as_deref(), Some("/a b"));
        assert_eq!(percent_decode("/%2e%2e/x").as_deref(), Some("/../x"));
        assert_eq!(percent_decode("/a%zz"), None);
        assert_eq!(percent_decode("/a%2"), None);
        assert_eq!(percent_decode("/a%00b"), None);
    }
}
