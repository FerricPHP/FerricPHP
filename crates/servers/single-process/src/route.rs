// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a request path is: a static file, a PHP script (with the
//! `PATH_INFO` after it, as nginx's `fastcgi_split_path_info
//! ^(.+\.php)(/.+)$` splits it), the index page (`--index-page`), or nothing;
//! or, with `--router`, as `php -S` maps it ([`walk`]).

use php_cli_server::request::{normalize_vpath, Request};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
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

/// Normalises a relative path under the document root, returning `None` if it
/// would escape above the root or is empty.
#[must_use]
pub fn clean_relative(path: &str) -> Option<PathBuf> {
    let segs = segments(path)?;
    if segs.is_empty() {
        return None;
    }
    let mut out = PathBuf::new();
    for s in segs {
        out.push(s);
    }
    Some(out)
}

/// Whether `name` is a PHP script by its extension: `.php` exactly, as
/// nginx's `location ~ \.php$` and php-fpm's `security.limit_extensions`
/// (`strcmp`) have it. `shell.PHP` is not run: an upload filter that refuses
/// `.php` must not be one capital letter from code execution. (With
/// `--router`, `php -S`'s rule applies: it takes any case.)
#[must_use]
pub fn is_php(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| e == "php")
}

/// Whether `path` has `.php` in any case: never sent as a file, so that
/// `config.PHP` is neither run nor shown (404).
#[must_use]
pub fn looks_like_php(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("php"))
}

/// Whether the decoded request path names something no client should be
/// sent as a file: a dot file or anything below a dot directory (`.env`,
/// `.git/config`, `.htaccess`; not `.well-known`, RFC 8615), a `php.ini`,
/// or an editor's or a person's copy of a file ([`is_backup`]).
#[must_use]
pub fn is_private(path: &str) -> bool {
    segments(path).is_none_or(|segs| {
        segs.iter()
            .any(|s| s.starts_with('.') && *s != ".well-known")
            || segs
                .last()
                .is_some_and(|s| s.eq_ignore_ascii_case("php.ini") || is_backup(s))
    })
}

/// Whether file name `name` is a copy an editor or a person left beside a
/// file: `config.php~`, `#config.php#`, `config.php.bak` (also `.orig`,
/// `.old`, `.save`, `.swp`, `.swo`), and any `*.php.*` (`config.php.dist`,
/// `wp-config.php.1`). Served as a file, a script's copy shows its source,
/// passwords included.
#[must_use]
pub fn is_backup(name: &str) -> bool {
    const COPIES: [&str; 6] = ["bak", "orig", "old", "save", "swp", "swo"];
    let lower = name.to_ascii_lowercase();
    name.ends_with('~')
        || (name.len() > 1 && name.starts_with('#') && name.ends_with('#'))
        || lower.contains(".php.")
        || lower
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && COPIES.contains(&ext))
}

/// Whether `file`, its symbolic links followed, lies under `root` (which
/// is canonical): `--no-symlinks-out`. A file that cannot be resolved is
/// not.
#[must_use]
pub fn is_beneath(root: &Path, file: &Path) -> bool {
    std::fs::canonicalize(file).is_ok_and(|real| real.starts_with(root))
}

/// Whether `file` is one of `files`, by device and inode: through a link,
/// under another name, and after either was replaced.
#[must_use]
pub fn is_one_of(file: &Path, files: &[PathBuf]) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |p: &Path| p.metadata().ok().map(|m| (m.dev(), m.ino()));
    let Some(ours) = id(file) else {
        return false;
    };
    files.iter().any(|p| id(p) == Some(ours))
}

/// Default ordered directory index filenames (`index.php`, then `index.html`).
pub const DEFAULT_INDEX_FILES: &[&str] = &["index.php", "index.html"];

/// Upper bound on path segments probed against the filesystem for `.php`
/// `PATH_INFO` splits or `--router` directory walks.
const MAX_FS_PROBES: usize = 64;

/// Zero-syscall fast path for [`resolve_with`]: resolves a non-PHP path
/// directly from `known_file` (or rejects `..` traversal as `BadRequest`)
/// without touching the filesystem. Returns `None` when filesystem resolution
/// is needed (which the caller can run on `spawn_blocking`).
pub fn resolve_cached(
    root: &Path,
    path: &str,
    known_file: impl Fn(&Path) -> bool,
) -> Option<Target> {
    let Some(segs) = segments(path) else {
        return Some(Target::BadRequest);
    };
    if segs.iter().any(|s| is_php(s)) {
        return None;
    }
    let mut fs = root.to_path_buf();
    for seg in &segs {
        fs.push(seg);
    }
    known_file(&fs).then_some(Target::Static(fs))
}

/// Resolves the decoded request path `path` under `root`. A directory
/// tries `index.php`, then `index.html`; a path that is no file
/// takes `index_page` when that exists.
pub fn resolve(root: &Path, path: &str, index_page: Option<&str>) -> Target {
    resolve_with(root, path, index_page, DEFAULT_INDEX_FILES, |_| false)
}

/// [`resolve`], where `index_files` lists the directory index filenames to try
/// in order and `known_file` says a path is a regular file already (the static
/// cache holds it, and its watcher vouches for it): such a path is `Static`
/// without a `stat`.
pub fn resolve_with<S: AsRef<str>>(
    root: &Path,
    path: &str,
    index_page: Option<&str>,
    index_files: &[S],
    known_file: impl Fn(&Path) -> bool,
) -> Target {
    let Some(segs) = segments(path) else {
        return Target::BadRequest;
    };
    let final_is_php = segs.last().is_some_and(|s| is_php(s));
    let mut fs = root.to_path_buf();
    let mut prefix_missing = false;
    let mut php_probes = 0usize;
    for (i, seg) in segs.iter().enumerate() {
        fs.push(seg);
        if !prefix_missing && is_php(seg) && php_probes < MAX_FS_PROBES {
            php_probes += 1;
            match fs.metadata() {
                Ok(m) if m.is_file() => {
                    let rest = &segs[i + 1..];
                    return Target::Script {
                        filename: fs,
                        name: format!("/{}", segs[..=i].join("/")),
                        path_info: (!rest.is_empty()).then(|| format!("/{}", rest.join("/"))),
                    };
                }
                Ok(m) if m.is_dir() => {}
                // Once a prefix does not exist (or is not a directory), no
                // deeper path under it can exist either: stop probing.
                _ => prefix_missing = true,
            }
        }
    }
    if !final_is_php && known_file(&fs) {
        return Target::Static(fs);
    }
    // One `stat` tells a file from a directory.
    let meta = if prefix_missing {
        None
    } else {
        fs.metadata().ok()
    };
    if meta.as_ref().is_some_and(std::fs::Metadata::is_file) {
        // TOCTOU-001: never serve a `.php` file as static source even if it
        // appeared on disk between the loop check and this `metadata()`.
        if final_is_php {
            return Target::Script {
                filename: fs,
                name: format!("/{}", segs.join("/")),
                path_info: None,
            };
        }
        return Target::Static(fs);
    }
    if meta.as_ref().is_some_and(std::fs::Metadata::is_dir) {
        for index in index_files {
            let index = index.as_ref();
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
    match index_page {
        Some(fc) if root.join(fc).is_file() => Target::Script {
            filename: root.join(fc),
            name: format!("/{}", fc.trim_start_matches('/')),
            path_info: None,
        },
        _ => Target::NotFound,
    }
}

/// Maps the request path `raw_path` (as sent, still percent-encoded) as
/// `php -S` does: URL-decoded and normalised, then walked up from the full
/// path to the nearest file or directory under `root`. A directory takes
/// its `index.php`, then its `index.html`; what was cut off on the way is
/// `path_info`. `path_translated` stays unset when nothing maps. The
/// request carries `vpath`, `path_info`, `path_translated` and `ext`
/// (`php_cli_server_request_translate_vpath()`).
pub fn walk(root: &Path, raw_path: &str) -> Request {
    let vpath = normalize_vpath(raw_path.as_bytes());
    let depth = vpath
        .split(|&b| b == b'/')
        .filter(|s| !s.is_empty())
        .count();
    let mut request = Request {
        vpath: Some(vpath),
        ..Request::default()
    };
    // Cap directory-walk depth so a hostile URI with thousands of segments
    // cannot amplify into thousands of synchronous `stat(2)` calls.
    if depth <= MAX_FS_PROBES {
        request.translate_vpath(root.as_os_str().as_bytes());
        request.compute_ext();
    }
    request
}

/// The target of a [`walk`]ed request: a PHP script (by its extension) with
/// its `PATH_INFO`, another file as static, `NotFound` when nothing maps,
/// `BadRequest` for a NUL in the path.
pub fn walked_target(request: &Request) -> Target {
    let lossy = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    if request.vpath.as_deref().is_some_and(|v| v.contains(&0))
        || request.path_info.as_deref().is_some_and(|p| p.contains(&0))
    {
        return Target::BadRequest;
    }
    let Some(translated) = &request.path_translated else {
        return Target::NotFound;
    };
    let file = PathBuf::from(OsString::from_vec(translated.clone()));
    if request.is_php_script() {
        Target::Script {
            filename: file,
            name: lossy(request.vpath.as_deref().unwrap_or_default()),
            path_info: request.path_info.as_deref().map(lossy),
        }
    } else {
        Target::Static(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("php-server-route-{tag}-{}", std::process::id()));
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
    fn only_lower_case_php_is_a_script() {
        let root = tree("case");
        std::fs::write(root.join("shell.PHP"), "<?php").unwrap();
        std::fs::write(root.join("x.Php"), "<?php").unwrap();
        assert!(is_php("a.php") && !is_php("a.PHP") && !is_php("a.Php") && !is_php("a.phtml"));
        assert!(looks_like_php(Path::new("a.PHP")) && looks_like_php(Path::new("/d/a.php")));
        assert!(!looks_like_php(Path::new("a.phps")) && !looks_like_php(Path::new("php")));
        for name in ["shell.PHP", "x.Php"] {
            assert_eq!(
                resolve(&root, &format!("/{name}"), None),
                Target::Static(root.join(name)),
                "{name} is a file, which serve_static refuses"
            );
        }
        assert!(matches!(
            resolve(&root, "/info.php", None),
            Target::Script { .. }
        ));
    }

    #[test]
    fn a_known_file_is_static_without_a_stat() {
        let root = PathBuf::from("/nonexistent-php-server-root");
        let known = root.join("a/b.css");
        let t = resolve_with(&root, "/a/b.css", None, DEFAULT_INDEX_FILES, |p| p == known);
        assert_eq!(t, Target::Static(known.clone()));
        assert_eq!(
            resolve_with(&root, "/a/c.css", None, DEFAULT_INDEX_FILES, |p| p == known),
            Target::NotFound
        );
    }

    #[test]
    fn paths_resolve_as_an_nginx_php_site_does() {
        let root = tree("nginx");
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
        // Custom --index-files list overrides the default index.php, index.html order.
        std::fs::write(root.join("blog/home.html"), "home").unwrap();
        assert_eq!(
            resolve_with(&root, "/blog/", None, &["home.html", "index.html"], |_| {
                false
            }),
            Target::Static(root.join("blog/home.html"))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn php_s_walks_up_from_a_missing_path() {
        let root = tree("walk");
        let script = |name: &str, path_info: Option<&str>| Target::Script {
            filename: root.join(name.trim_start_matches('/')),
            name: name.to_string(),
            path_info: path_info.map(str::to_string),
        };
        let target = |p: &str| walked_target(&walk(&root, p));
        assert_eq!(target("/info.php"), script("/info.php", None));
        assert_eq!(target("/info.php/a/b"), script("/info.php", Some("/a/b")));
        // The directory's index, whose name replaces the path.
        assert_eq!(target("/"), script("/index.php", None));
        assert_eq!(
            target("/blog/"),
            Target::Static(root.join("blog/index.html"))
        );
        assert_eq!(
            target("/blog/assets/app.css"),
            Target::Static(root.join("blog/assets/app.css"))
        );
        // No index page: the walk ends at the root's index.php with
        // the missing path as PATH_INFO.
        assert_eq!(
            target("/2024/hello-world"),
            script("/index.php", Some("/2024/hello-world"))
        );
        // A static file with a path after it is the file, with PATH_INFO.
        let r = walk(&root, "/blog/assets/app.css/extra");
        assert_eq!(r.path_info.as_deref(), Some(&b"/extra"[..]));
        assert_eq!(
            walked_target(&r),
            Target::Static(root.join("blog/assets/app.css"))
        );
        assert_eq!(target("/blog/../info.php"), script("/info.php", None));
        assert_eq!(target("/%69nfo.php"), script("/info.php", None));
        assert_eq!(target("/../../info.php"), script("/info.php", None));
        // A directory without an index is nothing (no walk further up).
        std::fs::create_dir_all(root.join("empty")).unwrap();
        assert_eq!(target("/empty/"), Target::NotFound);
        assert_eq!(target("/a%00b"), Target::BadRequest);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_link_out_of_the_root_is_not_beneath_it() {
        let base = std::env::temp_dir().join(format!("php-server-beneath-{}", std::process::id()));
        let root = base.join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(base.join("outside.txt"), b"x").unwrap();
        std::fs::write(root.join("sub/inside.txt"), b"x").unwrap();
        std::os::unix::fs::symlink(base.join("outside.txt"), root.join("out.txt")).unwrap();
        std::os::unix::fs::symlink("sub/inside.txt", root.join("in.txt")).unwrap();
        let root = std::fs::canonicalize(&root).unwrap();
        assert!(is_beneath(&root, &root.join("sub/inside.txt")));
        assert!(is_beneath(&root, &root.join("in.txt")));
        assert!(!is_beneath(&root, &root.join("out.txt")));
        assert!(!is_beneath(&root, &root.join("missing.txt")));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn dot_files_and_php_ini_are_private() {
        for p in [
            "/.env",
            "/.git/config",
            "/a/.htpasswd",
            "/a/../.env",
            "/php.ini",
            "/x/PHP.INI",
            "/config.php~",
            "/#config.php#",
            "/config.php.bak",
            "/wp-config.php.orig",
            "/a/settings.inc.OLD",
            "/config.php.save",
            "/config.php.swp",
            "/config.php.dist",
            "/wp-config.PHP.1",
        ] {
            assert!(is_private(p), "{p}");
        }
        for p in [
            "/",
            "/a.txt",
            "/.well-known/acme-challenge/x",
            "/a/./b.css",
            "/.git/../a.css",
            "/php.ini.html",
            "/#",
            "/bak",
            "/.well-known/old",
            "/notes.txt",
            "/old/a.css",
            "/phpinfo.html",
        ] {
            assert!(!is_private(p), "{p}");
        }
    }

    #[test]
    fn a_file_is_known_by_its_inode() {
        let root = tree("private");
        let key = root.join("key.pem");
        std::fs::write(&key, "k").unwrap();
        let _ = std::os::unix::fs::symlink(&key, root.join("link.txt"));
        let _ = std::fs::hard_link(&key, root.join("hard.txt"));
        let files = [key.clone()];
        assert!(is_one_of(&key, &files));
        assert!(is_one_of(&root.join("link.txt"), &files));
        assert!(is_one_of(&root.join("hard.txt"), &files));
        assert!(!is_one_of(&root.join("info.php"), &files));
        assert!(!is_one_of(&root.join("none"), &files));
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

    #[test]
    fn php_files_are_never_returned_as_static_and_deep_paths_are_bounded() {
        // TOCTOU-001: even if `known_file` claims a `.php` path is cached,
        // `resolve_cached` and `resolve_with` never return `Target::Static`
        // for a `.php` file.
        let root = tree("security");
        let secret = root.join("info.php");
        assert_eq!(resolve_cached(&root, "/info.php", |_| true), None);
        assert_eq!(
            resolve_with(&root, "/info.php", None, DEFAULT_INDEX_FILES, |_| true),
            Target::Script {
                filename: secret,
                name: "/info.php".to_string(),
                path_info: None,
            }
        );
        // Non-PHP cached file still resolves with zero syscalls via resolve_cached.
        let css = root.join("blog/assets/app.css");
        assert_eq!(
            resolve_cached(&root, "/blog/assets/app.css", |p| p == css),
            Some(Target::Static(css))
        );
        // ASYNCBLOCK-003 / ASYNCBLOCK-004: deep nonexistent paths with many
        // `.php` or slash segments terminate cleanly without walking thousands
        // of segments.
        let many_php = "/a.php".repeat(500);
        assert_eq!(resolve(&root, &many_php, None), Target::NotFound);
        let deep_walk = "/x".repeat(500);
        assert_eq!(walked_target(&walk(&root, &deep_walk)), Target::NotFound);
        let _ = std::fs::remove_dir_all(&root);
    }
}
