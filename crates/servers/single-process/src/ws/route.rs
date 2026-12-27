// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Which handler file a WebSocket request runs, and whether a request asks
//! for a WebSocket at all (RFC 6455 §4.2.1).
//!
//! A request path maps into the handler root as a page path maps into the
//! document root: `/chat` runs `chat.php` or `chat/index.php`, `/` runs
//! `index.php`, and a path deeper than any file runs the deepest handler
//! above it with the rest as `PATH_INFO` (`/orders/42` runs `orders.php`,
//! `PATH_INFO` `/42`, when there is no `orders/42.php`). Segments starting
//! with a dot are refused, so nothing climbs out of the root or reaches a
//! dot file, and a file a link leads out of the root is not run.

use http::{header, HeaderMap, Method, Version};
use std::path::{Path, PathBuf};

/// A request path's handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handler {
    /// The handler file, absolute.
    pub file: PathBuf,
    /// `SCRIPT_NAME`: the file's path under the handler root, from `/`.
    pub name: String,
    /// `PATH_INFO`: what the path has below the handler, if anything.
    pub path_info: Option<String>,
}

/// The most path segments looked at: a longer path has no handler.
const MAX_SEGMENTS: usize = 32;

/// The handler of the decoded request `path` under `root` (absolute and
/// canonical); `None` when it has none (404).
#[must_use]
pub fn resolve(root: &Path, path: &str) -> Option<Handler> {
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() > MAX_SEGMENTS
        || segs
            .iter()
            .any(|s| s.starts_with('.') || s.contains('\\') || s.contains('\0'))
    {
        return None;
    }
    for k in (0..=segs.len()).rev() {
        let prefix = segs[..k].join("/");
        let path_info = (k < segs.len()).then(|| format!("/{}", segs[k..].join("/")));
        let mut candidates = Vec::with_capacity(3);
        if k > 0 {
            if k == segs.len() && segs[k - 1].len() > 4 && super::is_php_name(segs[k - 1]) {
                candidates.push(prefix.clone());
            }
            candidates.push(format!("{prefix}.php"));
        }
        candidates.push(if prefix.is_empty() {
            "index.php".to_string()
        } else {
            format!("{prefix}/index.php")
        });
        for rel in candidates {
            if let Some(file) = inside(root, &rel) {
                return Some(Handler {
                    file,
                    name: format!("/{rel}"),
                    path_info,
                });
            }
        }
    }
    None
}

/// `root/rel` when it is a regular file whose real path is under `root`.
fn inside(root: &Path, rel: &str) -> Option<PathBuf> {
    let candidate = root.join(rel);
    let resolved = std::fs::canonicalize(&candidate).ok()?;
    (resolved.starts_with(root) && resolved.is_file()).then_some(candidate)
}

/// What a request says about a WebSocket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Upgrade {
    /// It does not ask for one.
    No,
    /// A valid opening handshake: the client's `Sec-WebSocket-Key`.
    Yes(String),
    /// It asks for one with a version other than 13: 426 with
    /// `Sec-WebSocket-Version: 13` (RFC 6455 §4.4).
    BadVersion,
    /// It asks for one but the handshake is malformed: 400.
    Bad,
}

/// Whether `token` is one of the comma-separated tokens of the `name`
/// headers, ignoring case.
fn has_token(headers: &HeaderMap, name: &header::HeaderName, token: &str) -> bool {
    headers.get_all(name).iter().any(|v| {
        v.to_str()
            .is_ok_and(|s| s.split(',').any(|t| t.trim().eq_ignore_ascii_case(token)))
    })
}

/// What the request's method, version and headers say about a WebSocket
/// (RFC 6455 §4.2.1). Only an HTTP/1.1 `GET` with `Upgrade: websocket` and
/// `Connection: upgrade` asks for one.
#[must_use]
pub fn upgrade(method: &Method, version: Version, headers: &HeaderMap) -> Upgrade {
    if !has_token(headers, &header::UPGRADE, "websocket")
        || !has_token(headers, &header::CONNECTION, "upgrade")
    {
        return Upgrade::No;
    }
    if method != Method::GET || version != Version::HTTP_11 {
        return Upgrade::Bad;
    }
    let versions = headers.get_all(header::SEC_WEBSOCKET_VERSION);
    if versions.iter().count() != 1 || versions.iter().any(|v| v.as_bytes() != b"13") {
        return Upgrade::BadVersion;
    }
    let keys = headers.get_all(header::SEC_WEBSOCKET_KEY);
    let mut keys = keys.iter();
    let (Some(key), None) = (keys.next(), keys.next()) else {
        return Upgrade::Bad;
    };
    // A base64 encoding of 16 bytes: 22 characters and `==`.
    let key = key.to_str().unwrap_or_default().trim();
    let valid = key.len() == 24
        && key.ends_with("==")
        && key[..22]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/');
    if valid {
        Upgrade::Yes(key.to_string())
    } else {
        Upgrade::Bad
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "php-server-ws-route-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let root = base.join("ws");
        for d in ["", "orders", "chat", "deep/er"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in [
            "index.php",
            "chat.php",
            "orders/index.php",
            "orders/room1.php",
            "deep.php",
            ".hidden.php",
        ] {
            std::fs::write(root.join(f), "<?php return [];").unwrap();
        }
        std::fs::write(base.join("outside.php"), "<?php").unwrap();
        std::os::unix::fs::symlink(base.join("outside.php"), root.join("link.php")).unwrap();
        (base, std::fs::canonicalize(&root).unwrap())
    }

    /// What `resolve` finds when `rel` is the handler.
    fn handler(root: &Path, rel: &str, info: Option<&str>) -> Option<Handler> {
        let file = root.join(rel);
        file.is_file().then(|| Handler {
            file,
            name: format!("/{rel}"),
            path_info: info.map(str::to_string),
        })
    }

    #[test]
    fn paths_map_to_handlers_as_pages_map_to_scripts() {
        let (base, r) = root();
        assert_eq!(resolve(&r, "/"), handler(&r, "index.php", None));
        assert_eq!(resolve(&r, "/chat"), handler(&r, "chat.php", None));
        assert_eq!(resolve(&r, "/chat.php"), handler(&r, "chat.php", None));
        assert_eq!(
            resolve(&r, "/orders"),
            handler(&r, "orders/index.php", None)
        );
        assert_eq!(
            resolve(&r, "/orders/room1"),
            handler(&r, "orders/room1.php", None)
        );
        assert_eq!(
            resolve(&r, "/orders/42"),
            handler(&r, "orders/index.php", Some("/42"))
        );
        assert_eq!(
            resolve(&r, "/deep/er/still"),
            handler(&r, "deep.php", Some("/er/still"))
        );
        assert_eq!(
            resolve(&r, "/nothing/here"),
            handler(&r, "index.php", Some("/nothing/here"))
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn dot_segments_and_links_out_of_the_root_have_no_handler() {
        let (base, r) = root();
        assert_eq!(resolve(&r, "/../outside"), None);
        assert_eq!(resolve(&r, "/.hidden"), None);
        assert_eq!(resolve(&r, "/chat/./x"), None);
        assert_eq!(
            resolve(&r, "/link"),
            handler(&r, "index.php", Some("/link")),
            "a link out of the root is not a handler"
        );
        let deep = "/a".repeat(MAX_SEGMENTS + 1);
        assert_eq!(resolve(&r, &deep), None);
        std::fs::remove_dir_all(base).unwrap();
    }

    fn headers(list: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in list {
            h.append(
                header::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                v.parse().unwrap(),
            );
        }
        h
    }

    const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

    #[test]
    fn an_opening_handshake_is_recognised() {
        let ok = headers(&[
            ("upgrade", "WebSocket"),
            ("connection", "keep-alive, Upgrade"),
            ("sec-websocket-version", "13"),
            ("sec-websocket-key", KEY),
        ]);
        assert_eq!(
            upgrade(&Method::GET, Version::HTTP_11, &ok),
            Upgrade::Yes(KEY.to_string())
        );
        assert_eq!(upgrade(&Method::POST, Version::HTTP_11, &ok), Upgrade::Bad);
        assert_eq!(upgrade(&Method::GET, Version::HTTP_10, &ok), Upgrade::Bad);
        let plain = headers(&[("connection", "keep-alive")]);
        assert_eq!(upgrade(&Method::GET, Version::HTTP_11, &plain), Upgrade::No);
        let v8 = headers(&[
            ("upgrade", "websocket"),
            ("connection", "upgrade"),
            ("sec-websocket-version", "8"),
            ("sec-websocket-key", KEY),
        ]);
        assert_eq!(
            upgrade(&Method::GET, Version::HTTP_11, &v8),
            Upgrade::BadVersion
        );
        let bad_key = headers(&[
            ("upgrade", "websocket"),
            ("connection", "upgrade"),
            ("sec-websocket-version", "13"),
            ("sec-websocket-key", "short"),
        ]);
        assert_eq!(
            upgrade(&Method::GET, Version::HTTP_11, &bad_key),
            Upgrade::Bad
        );
    }
}
