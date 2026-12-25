// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The server's configuration, from its command line for now (the plan's
//! TOML file comes with the listeners and TLS).

use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::PathBuf;

use crate::statics;

/// What `--help` prints.
pub const USAGE: &str = "\
usage: php-server [options]

  -l, --listen ADDR:PORT    address to listen on (default 127.0.0.1:8080, or
                            127.0.0.1:443 as root / 127.0.0.1:8443 otherwise
                            with --secure)
      --secure              serve HTTPS on 127.0.0.1:443 (root/sudo) or
                            127.0.0.1:8443 (non-root) using cert.pem / key.pem
                            (auto-generates self-signed certs via openssl if
                            missing)
  -t, --docroot DIR         document root (default: the current directory)
  -u, --user USER[:GROUP]   started as root: the user (and group) PHP runs as,
                            after the port is bound and the TLS files read
                            (default under sudo: the user who ran sudo;
                            otherwise root is refused)
      --allow-root          let PHP run as root
      --server-name NAME    the SERVER_NAME scripts get (default: the address
                            the connection came in on; never the Host header)
  -d NAME=VALUE             an INI setting (repeatable)
      --index-page F        script for paths that are no file (default index.php;
                            'none' answers 404 instead)
      --index-files LIST    comma-separated directory index files tried in order
                            (default index.php,index.html)
      --error-page FILE     file under the document root to serve on error
                            responses (e.g. 404.html or 404.php; default:
                            built-in error page)
      --router SCRIPT       router script, run for every request as `php -S SCRIPT`
                            does; `return false` serves the static file (or runs
                            the requested PHP script); not with --worker
      --php-threads N       PHP threads, one VM each (default: available CPUs)
      --worker FILE         worker mode: FILE (under the document root, or
                            absolute) boots the application once per PHP
                            thread and handles requests with
                            php_server_handle_request()
      --max-requests N      requests a worker handles before its VM is
                            replaced (default 0: no limit)
      --network-threads N   network threads (default: available CPUs)
      --queue N             requests waiting for a PHP thread before 503 (default 512)
      --max-body BYTES      largest request body (default: PHP's post_max_size,
                            8 MiB unless -d sets it, or 64 MiB when that is 0;
                            413 above it)
      --header-timeout SEC  seconds a client has to send a request's head
                            (default 30)
      --body-timeout SEC    seconds a client may be silent while sending a request's
                            body (default 30; 408 after it)
      --grace SEC           seconds in-flight requests get to finish on SIGINT or
                            SIGTERM (default 10)
      --static-max BYTES    largest file kept in memory (default 16 MiB; larger
                            ones stream from disk)
      --static-cache BYTES  memory for static files in all (default 128 MiB)
      --no-static-watch     do not watch served directories with inotify; every
                            cached file is checked with a stat at the
                            --static-revalidate interval instead
      --static-revalidate SEC
                            seconds a cached file goes without a stat (default
                            60; 0: never, relying on the watcher alone)
      --static-precompressed
                            serve a .br, .zst or .gz sibling of a file when the
                            client's Accept-Encoding allows it (with Vary)
      --static-gzip         gzip a text file on its first request when it has
                            no .gz sibling, and keep the result
      --static-cache-control [EXT,..:]VALUE
                            Cache-Control for static files, for the given
                            extensions or all (repeatable; the first match
                            wins), e.g. 'css,js:public, max-age=31536000'
      --static-expires [EXT,..:]DURATION
                            Expires (and max-age) for static files: 30s, 10m,
                            2h, 7d, 1w, 1y, plain seconds, or 'off'
                            (repeatable; the first match wins)
      --no-symlinks-out     serve and run nothing whose real path, symbolic links
                            followed, lies outside the document root (404;
                            default: links are followed wherever they point)
      --serve-hidden        serve dot files, what lies below dot directories,
                            php.ini and copies of files (name~, #name#, .bak,
                            .orig, .old, .save, .swp, .swo, *.php.*) as static
                            files (default: 404, except for .well-known; with
                            --router the script decides)
      --ws-root DIR         WebSocket handlers: a request asking for a WebSocket
                            upgrade runs the handler file its path maps to under
                            DIR (/chat: chat.php or chat/index.php), relative to
                            the document root (default: its ws directory, when
                            there is one; 'none': no WebSockets). Plain HTTP
                            requests into DIR are answered 404
      --ws-threads N        PHP threads for WebSocket events, for each handler
                            lifetime (per-event and persistent), each started
                            when its first connection comes (default:
                            available CPUs)
  -h, --help                this text
";

/// What `--help` prints: [`USAGE`] and the options of the network side.
pub fn usage() -> String {
    format!(
        "{USAGE}\nnetwork, cache and TLS options:\n{}{}{}{}",
        crate::listener::USAGE,
        crate::tuning::USAGE,
        crate::cache::USAGE,
        crate::tls::USAGE
    )
}

/// The configuration.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // one per on/off option
pub struct Config {
    /// The address to listen on.
    pub listen: SocketAddr,
    /// The document root, absolute.
    pub document_root: PathBuf,
    /// `--serve-hidden`: static files may be dot files, `php.ini` and
    /// copies of files.
    pub serve_hidden: bool,
    /// `--no-symlinks-out`: no file whose real path is outside the root.
    pub no_symlinks_out: bool,
    /// Files never served, absolute: the TLS key and certificate.
    pub private_files: Vec<PathBuf>,
    /// The script, relative to the document root, for a path that is no
    /// file (`try_files $uri /index.php` in an nginx site); `None` for 404.
    pub index_page: Option<String>,
    /// Ordered directory index filenames (default `index.php`, `index.html`).
    pub index_files: Vec<String>,
    /// Custom error page relative to the document root (`--error-page`).
    pub error_page: Option<String>,
    /// The router script, absolute (`--router`): runs for every request.
    pub router: Option<PathBuf>,
    /// The router as given on the command line: `php -S` reports it as
    /// `SCRIPT_FILENAME` for a request the router handles but no file maps to.
    pub router_arg: Option<PathBuf>,
    /// The PHP threads, each with its own VM and allocator.
    pub php_threads: usize,
    /// Worker mode's script, absolute (`--worker`).
    pub worker: Option<PathBuf>,
    /// Requests a worker handles before its VM is replaced (0: no limit).
    pub max_requests: usize,
    /// The tokio runtime's worker threads.
    pub network_threads: usize,
    /// The listener options (`SO_REUSEPORT`, backlog).
    pub net: crate::listener::NetConfig,
    /// HTTP/1 and HTTP/2 tuning.
    pub tuning: crate::tuning::Tuning,
    /// The response cache of the network threads.
    pub cache: crate::cache::CacheConfig,
    /// TLS.
    pub tls: crate::tls::TlsConfig,
    /// `--secure`: default to `https://127.0.0.1:443` with `cert.pem`/`key.pem`,
    /// auto-generating self-signed certs via `openssl` if absent.
    pub secure: bool,
    /// Requests that may wait for a PHP thread; one more is answered 503.
    pub queue: usize,
    /// The largest request body.
    pub max_body: usize,
    /// The seconds a client has to send a request's head.
    pub header_timeout: u64,
    /// The seconds a client may send nothing while the request's body is
    /// read, before a 408.
    pub body_timeout: u64,
    /// The seconds in-flight requests get to finish at shutdown.
    pub grace: u64,
    /// The largest file the static cache keeps in memory.
    pub static_max: u64,
    /// The bytes the static cache keeps in all.
    pub static_cache: u64,
    /// Whether inotify watches the served directories.
    pub static_watch: bool,
    /// Seconds a cached file goes without a `stat`.
    pub static_revalidate: u64,
    /// Serve precompressed siblings.
    pub static_precompressed: bool,
    /// Gzip text files on their first request.
    pub static_gzip: bool,
    /// `Cache-Control` rules for static files.
    pub static_cache_control: Vec<statics::ExtRule<http::HeaderValue>>,
    /// `Expires` rules for static files.
    pub static_expires: Vec<statics::ExtRule<Option<statics::Expiry>>>,
    /// `-d` settings, after the SAPI's defaults.
    pub ini: Vec<(String, String)>,
    /// `--user`: whom PHP runs as when the server starts as root.
    pub user: Option<String>,
    /// `--allow-root`: PHP may run as root.
    pub allow_root: bool,
    /// `--server-name`: `SERVER_NAME`; the local address when `None`.
    pub server_name: Option<String>,
    /// The WebSocket handlers' root, absolute; `None`: no WebSockets.
    pub ws_root: Option<PathBuf>,
    /// `--ws-root` as given: `None` for the default (`ws` under the document
    /// root, when it exists), `Some(None)` for `none`.
    pub ws_root_arg: Option<Option<PathBuf>>,
    /// PHP threads for WebSocket events, for each handler lifetime.
    pub ws_threads: usize,
}

/// The command line's outcome.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)] // made once, at startup
pub enum Parsed {
    /// Serve with this configuration.
    Run(Config),
    /// `--help`.
    Help,
}

/// `std::thread::available_parallelism()`: honours CPU affinity and
/// cgroup quotas, so a container gets its own count.
fn cpus() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

/// The PHP threads without `--php-threads`: one per available CPU (honours
/// CPU affinity and cgroup quotas, capped at `php_memlimit::MAX_THREADS`).
/// `--php-threads N` still sets any count.
fn default_php_threads() -> usize {
    cpus().clamp(1, php_memlimit::MAX_THREADS)
}

impl Default for Config {
    fn default() -> Self {
        Config {
            listen: SocketAddr::from(([127, 0, 0, 1], 8080)),
            document_root: PathBuf::from("."),
            serve_hidden: false,
            no_symlinks_out: false,
            private_files: Vec::new(),
            index_page: Some("index.php".to_string()),
            index_files: vec!["index.php".to_string(), "index.html".to_string()],
            error_page: None,
            router: None,
            router_arg: None,
            php_threads: default_php_threads(),
            worker: None,
            max_requests: 0,
            network_threads: cpus(),
            net: crate::listener::NetConfig::default(),
            tuning: crate::tuning::Tuning::default(),
            cache: crate::cache::CacheConfig::default(),
            tls: crate::tls::TlsConfig::default(),
            secure: false,
            queue: 512,
            max_body: 8 << 20,
            header_timeout: 30,
            body_timeout: 30,
            grace: 10,
            static_max: 16 << 20,
            static_cache: 128 << 20,
            static_watch: true,
            static_revalidate: 60,
            static_precompressed: false,
            static_gzip: false,
            static_cache_control: Vec::new(),
            static_expires: Vec::new(),
            ini: Vec::new(),
            user: None,
            allow_root: false,
            server_name: None,
            ws_root: None,
            ws_root_arg: None,
            ws_threads: cpus(),
        }
    }
}

impl Config {
    /// Parses the command line (without the program name).
    ///
    /// # Errors
    /// A message for an unknown option, a missing or invalid value, or a
    /// document root that does not exist.
    #[allow(clippy::too_many_lines)] // one arm per option
    pub fn from_args(args: &[OsString]) -> Result<Parsed, String> {
        let mut cfg = Config::default();
        let mut listen_explicit = false;
        let mut max_body_given = false;
        let mut it = args.iter().map(|a| a.to_string_lossy().into_owned());
        while let Some(raw_arg) = it.next() {
            let (arg, mut inline_val) = if raw_arg.starts_with("--") {
                match raw_arg.split_once('=') {
                    Some((k, v)) => (k.to_string(), Some(v.to_string())),
                    None => (raw_arg, None),
                }
            } else {
                (raw_arg, None)
            };
            let mut value = |name: &str| {
                if let Some(v) = inline_val.take() {
                    Ok(v)
                } else {
                    it.next().ok_or_else(|| format!("{name} needs a value"))
                }
            };
            match arg.as_str() {
                "-h" | "--help" => return Ok(Parsed::Help),
                "-l" | "--listen" => {
                    let v = value(&arg)?;
                    cfg.listen = v.parse().map_err(|_| format!("invalid address: {v}"))?;
                    listen_explicit = true;
                }
                "--secure" => cfg.secure = true,
                "-t" | "--docroot" => cfg.document_root = PathBuf::from(value(&arg)?),
                "-u" | "--user" => cfg.user = Some(value(&arg)?),
                "--allow-root" => cfg.allow_root = true,
                "--server-name" => {
                    let v = value(&arg)?;
                    if v.is_empty() || v.bytes().any(|b| b.is_ascii_control()) {
                        return Err(format!("invalid {arg}: {v:?}"));
                    }
                    cfg.server_name = Some(v);
                }
                "-d" => {
                    let v = value(&arg)?;
                    let (k, val) = v.split_once('=').unwrap_or((v.as_str(), "1"));
                    cfg.ini.push((k.to_string(), val.to_string()));
                }
                "--index-page" => {
                    let v = value(&arg)?;
                    cfg.index_page = (v != "none").then_some(v);
                }
                "--index-files" => {
                    let v = value(&arg)?;
                    let files: Vec<String> = v
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect();
                    if files.is_empty() {
                        return Err(format!("{arg} needs at least one filename"));
                    }
                    cfg.index_files = files;
                }
                "--error-page" => {
                    let v = value(&arg)?;
                    let trimmed = v.trim_start_matches('/');
                    if trimmed.is_empty() || crate::route::clean_relative(trimmed).is_none() {
                        return Err(format!("invalid {arg}: {v}"));
                    }
                    cfg.error_page = Some(trimmed.to_string());
                }
                "--router" => cfg.router = Some(PathBuf::from(value(&arg)?)),
                "--php-threads" => cfg.php_threads = count(&arg, &value(&arg)?)?,
                "--worker" => cfg.worker = Some(PathBuf::from(value(&arg)?)),
                "--max-requests" => {
                    let v = value(&arg)?;
                    cfg.max_requests = v
                        .parse()
                        .map_err(|_| format!("{arg} needs a number, got {v}"))?;
                }
                "--network-threads" => cfg.network_threads = count(&arg, &value(&arg)?)?,
                "--queue" => cfg.queue = count(&arg, &value(&arg)?)?,
                "--max-body" => {
                    cfg.max_body = count(&arg, &value(&arg)?)?;
                    max_body_given = true;
                }
                "--header-timeout" => {
                    cfg.header_timeout =
                        u64::try_from(count(&arg, &value(&arg)?)?).unwrap_or(u64::MAX);
                }
                "--body-timeout" => {
                    cfg.body_timeout =
                        u64::try_from(count(&arg, &value(&arg)?)?).unwrap_or(u64::MAX);
                }
                "--grace" => {
                    let v = value(&arg)?;
                    cfg.grace = v
                        .parse()
                        .map_err(|_| format!("{arg} needs a number, got {v}"))?;
                }
                "--static-max" => {
                    cfg.static_max = u64::try_from(count(&arg, &value(&arg)?)?).unwrap_or(u64::MAX);
                }
                "--static-cache" => {
                    cfg.static_cache =
                        u64::try_from(count(&arg, &value(&arg)?)?).unwrap_or(u64::MAX);
                }
                "--serve-hidden" => cfg.serve_hidden = true,
                "--no-symlinks-out" => cfg.no_symlinks_out = true,
                "--no-static-watch" => cfg.static_watch = false,
                "--static-revalidate" => {
                    let v = value(&arg)?;
                    cfg.static_revalidate = v
                        .parse()
                        .map_err(|_| format!("{arg} needs a number, got {v}"))?;
                }
                "--ws-root" => {
                    let v = value(&arg)?;
                    if v.is_empty() {
                        return Err(format!("{arg} needs a directory or 'none'"));
                    }
                    cfg.ws_root_arg = Some((v != "none").then(|| PathBuf::from(v)));
                }
                "--ws-threads" => cfg.ws_threads = count(&arg, &value(&arg)?)?,
                "--static-precompressed" => cfg.static_precompressed = true,
                "--static-gzip" => cfg.static_gzip = true,
                "--static-cache-control" => {
                    let v = value(&arg)?;
                    cfg.static_cache_control.push(
                        statics::parse_rule(&v, statics::parse_cache_control)
                            .map_err(|e| format!("{arg}: {e}"))?,
                    );
                }
                "--static-expires" => {
                    let v = value(&arg)?;
                    cfg.static_expires.push(
                        statics::parse_rule(&v, statics::parse_expires)
                            .map_err(|e| format!("{arg}: {e}"))?,
                    );
                }
                other => {
                    let taken = cfg.net.option(other, &mut || value(other))?
                        || cfg.tuning.option(other, &mut || value(other))?
                        || cfg.cache.option(other, &mut || value(other))?
                        || cfg.tls.option(other, &mut || value(other))?;
                    if !taken {
                        return Err(format!("unknown option: {other}"));
                    }
                }
            }
            if let Some(extra) = inline_val {
                return Err(format!("{arg} does not take a value (got {extra})"));
            }
        }
        cfg.document_root = std::fs::canonicalize(&cfg.document_root)
            .map_err(|e| format!("document root {}: {e}", cfg.document_root.to_string_lossy()))?;
        if !cfg.document_root.is_dir() {
            return Err(format!(
                "document root {} is not a directory",
                cfg.document_root.to_string_lossy()
            ));
        }
        if let Some(w) = cfg.worker.take() {
            let w = std::fs::canonicalize(cfg.document_root.join(&w))
                .map_err(|e| format!("worker script {}: {e}", w.to_string_lossy()))?;
            cfg.worker = Some(w);
        }
        if let Some(r) = cfg.router.take() {
            if cfg.worker.is_some() {
                return Err("--router and --worker cannot be used together".to_string());
            }
            // Relative to the working directory, as `php -S`'s is.
            let canonical = std::fs::canonicalize(&r)
                .map_err(|e| format!("router script {}: {e}", r.to_string_lossy()))?;
            if !canonical.is_file() {
                return Err(format!(
                    "router script {} is not a file",
                    r.to_string_lossy()
                ));
            }
            cfg.router = Some(canonical);
            cfg.router_arg = Some(r);
        }
        if cfg.secure {
            if !listen_explicit {
                cfg.listen = SocketAddr::from(([127, 0, 0, 1], default_secure_port()));
            }
            if cfg.tls.cert.is_none() {
                cfg.tls.cert = Some(PathBuf::from("cert.pem"));
                if cfg.tls.key.is_none() {
                    cfg.tls.key = Some(PathBuf::from("key.pem"));
                }
            }
        }
        if !max_body_given {
            cfg.max_body = default_max_body(&cfg.ini);
        }
        cfg.php_threads = cfg.php_threads.min(php_memlimit::MAX_THREADS);
        cfg.ws_root = match &cfg.ws_root_arg {
            Some(None) => None,
            // The default: `ws` under the document root, when it exists.
            None => std::fs::canonicalize(cfg.document_root.join("ws"))
                .ok()
                .filter(|p| p.is_dir()),
            Some(Some(dir)) => {
                let dir = std::fs::canonicalize(cfg.document_root.join(dir))
                    .map_err(|e| format!("--ws-root {}: {e}", dir.to_string_lossy()))?;
                if !dir.is_dir() {
                    return Err(format!(
                        "--ws-root {} is not a directory",
                        dir.to_string_lossy()
                    ));
                }
                Some(dir)
            }
        };
        if cfg.ws_root.as_deref() == Some(cfg.document_root.as_path()) {
            return Err(
                "--ws-root cannot be the document root: its scripts would stop being pages"
                    .to_string(),
            );
        }
        cfg.tls.validate()?;
        Ok(Parsed::Run(cfg))
    }
}

impl Config {
    /// The static file cache's options.
    pub fn static_options(&self) -> statics::Options {
        let mut o = statics::Options::new(self.static_max, self.static_cache);
        o.watch = self.static_watch;
        o.revalidate_secs = self.static_revalidate;
        o.precompressed = self.static_precompressed;
        o.gzip = self.static_gzip;
        o.cache_control.clone_from(&self.static_cache_control);
        o.expires.clone_from(&self.static_expires);
        o
    }

    /// `SCRIPT_NAME` of the worker script: its path under the document
    /// root (or its absolute path when it lies outside).
    pub fn worker_name(&self) -> Option<String> {
        self.worker.as_ref().map(|script| {
            script.strip_prefix(&self.document_root).map_or_else(
                |_| script.to_string_lossy().into_owned(),
                |rel| format!("/{}", rel.to_string_lossy()),
            )
        })
    }
}

/// Default HTTPS port for `--secure`: 443 when running as root (including
/// under `sudo`), 8443 otherwise.
fn default_secure_port() -> u16 {
    // SAFETY: `geteuid` has no preconditions and always returns the caller's
    // effective UID.
    if unsafe { libc::geteuid() } == 0 {
        443
    } else {
        8443
    }
}

/// A count of at least 1.
fn count(name: &str, v: &str) -> Result<usize, String> {
    match v.parse::<usize>() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(format!("{name} needs a positive number, got {v}")),
    }
}

/// `--max-body` when it is not given: PHP's `post_max_size` (the last
/// `-d` that sets it, else 8M, read as `zend_ini_parse_quantity()` reads
/// it). PHP would drop a larger body anyway, and bodies are held in memory.
/// `post_max_size=0` sets no limit in PHP: 64 MiB here.
fn default_max_body(ini: &[(String, String)]) -> usize {
    let post_max = ini
        .iter()
        .rev()
        .find(|(k, _)| k == "post_max_size")
        .map_or(8 << 20, |(_, v)| {
            php_support::ini::parse_quantity(v.as_bytes()).0
        });
    match usize::try_from(post_max) {
        Ok(n) if n > 0 => n,
        _ => 64 << 20,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<OsString> {
        a.iter().map(OsString::from).collect()
    }

    #[test]
    fn options_are_read() {
        let Ok(Parsed::Run(cfg)) = Config::from_args(&args(&[
            "-l",
            "0.0.0.0:9000",
            "-t",
            "/",
            "-d",
            "memory_limit=256M",
            "-d",
            "display_errors",
            "--queue",
            "8",
            "--index-page",
            "none",
            "--index-files=home.php,home.html",
            "--error-page=404.html",
            "--static-cache",
            "1000",
            "--server-name",
            "www.example.com",
        ])) else {
            panic!("not parsed");
        };
        assert_eq!(cfg.listen, SocketAddr::from(([0, 0, 0, 0], 9000)));
        assert_eq!(cfg.document_root, PathBuf::from("/"));
        assert_eq!(
            cfg.ini,
            vec![
                ("memory_limit".to_string(), "256M".to_string()),
                ("display_errors".to_string(), "1".to_string()),
            ]
        );
        assert_eq!(cfg.queue, 8);
        assert_eq!(cfg.index_page, None);
        assert_eq!(cfg.index_files, vec!["home.php", "home.html"]);
        assert_eq!(cfg.error_page.as_deref(), Some("404.html"));
        assert_eq!(cfg.static_cache, 1000);
        assert_eq!(cfg.worker, None);
        assert_eq!(cfg.max_requests, 0);
        assert_eq!(cfg.static_max, 16 << 20);
        assert_eq!(cfg.router, None);
        assert_eq!(cfg.body_timeout, 30);
        assert_eq!(cfg.server_name.as_deref(), Some("www.example.com"));
    }

    #[test]
    fn the_body_limit_follows_post_max_size_unless_given() {
        let max_body = |a: &[&str]| {
            let Ok(Parsed::Run(cfg)) = Config::from_args(&args(a)) else {
                panic!("not parsed");
            };
            cfg.max_body
        };
        assert_eq!(max_body(&["-t", "/"]), 8 << 20);
        assert_eq!(max_body(&["-t", "/", "-d", "post_max_size=2M"]), 2 << 20);
        assert_eq!(max_body(&["-t", "/", "-d", "post_max_size=1g"]), 1 << 30);
        assert_eq!(max_body(&["-t", "/", "-d", "post_max_size=0"]), 64 << 20);
        assert_eq!(
            max_body(&["-t", "/", "-d", "post_max_size=2M", "--max-body", "100"]),
            100
        );
    }

    #[test]
    fn router_and_removed_flags_are_validated() {
        let script =
            std::env::temp_dir().join(format!("php-server-router-{}.php", std::process::id()));
        std::fs::write(&script, "<?php return false;").unwrap();
        let script_arg = script.to_string_lossy().into_owned();
        let Ok(Parsed::Run(cfg)) =
            Config::from_args(&args(&["--router", &script_arg, "--body-timeout", "5"]))
        else {
            panic!("not parsed");
        };
        assert_eq!(cfg.router, std::fs::canonicalize(&script).ok());
        assert_eq!(cfg.router_arg.as_deref(), Some(script.as_path()));
        assert_eq!(cfg.body_timeout, 5);
        assert!(Config::from_args(&args(&["--walk-paths"])).is_err());
        assert!(Config::from_args(&args(&["--error-page=../secret"])).is_err());
        assert!(Config::from_args(&args(&["--index-files="])).is_err());
        assert!(
            Config::from_args(&args(&["--router", &script_arg, "--worker", &script_arg])).is_err()
        );
        assert!(Config::from_args(&args(&["--router", "/no/such/router.php"])).is_err());
        assert!(Config::from_args(&args(&["--body-timeout", "0"])).is_err());
        let _ = std::fs::remove_file(&script);
    }

    #[test]
    fn limits_and_timeouts_are_read() {
        let Ok(Parsed::Run(cfg)) = Config::from_args(&args(&[
            "--network-threads",
            "2",
            "--max-body",
            "1048576",
            "--header-timeout",
            "7",
            "--body-timeout",
            "9",
            "--grace",
            "0",
            "--static-max",
            "4096",
            "--max-requests",
            "500",
        ])) else {
            panic!("not parsed");
        };
        assert_eq!(cfg.network_threads, 2);
        assert_eq!(cfg.max_body, 1_048_576);
        assert_eq!(cfg.header_timeout, 7);
        assert_eq!(cfg.body_timeout, 9);
        assert_eq!(cfg.grace, 0);
        assert_eq!(cfg.static_max, 4096);
        assert_eq!(cfg.max_requests, 500);
        assert!(Config::from_args(&args(&["--grace", "-1"])).is_err());
        assert!(Config::from_args(&args(&["--max-body", "0"])).is_err());
        assert!(Config::from_args(&args(&["--header-timeout", "0"])).is_err());
        assert!(Config::from_args(&args(&["--body-timeout"])).is_err());
    }

    #[test]
    fn static_options_are_read() {
        let Ok(Parsed::Run(cfg)) = Config::from_args(&args(&[
            "--no-static-watch",
            "--static-revalidate",
            "0",
            "--static-precompressed",
            "--static-gzip",
            "--static-cache-control",
            "css,js:public, max-age=60",
            "--static-cache-control",
            "no-cache",
            "--static-expires",
            "png:7d",
        ])) else {
            panic!("not parsed");
        };
        let o = cfg.static_options();
        assert!(!o.watch && o.precompressed && o.gzip);
        assert_eq!(o.revalidate_secs, 0);
        assert_eq!(o.cache_control.len(), 2);
        assert_eq!(o.expires.len(), 1);
        let Ok(Parsed::Run(cfg)) = Config::from_args(&args(&[])) else {
            panic!("not parsed");
        };
        let o = cfg.static_options();
        assert!(o.watch && !o.precompressed && !o.gzip);
        assert_eq!(o.revalidate_secs, 60);
        assert!(Config::from_args(&args(&["--static-expires", "css:soon"])).is_err());
        assert!(Config::from_args(&args(&["--static-revalidate", "x"])).is_err());
    }

    #[test]
    fn php_threads_are_taken_as_given_up_to_the_allocator_limit() {
        let Ok(Parsed::Run(cfg)) = Config::from_args(&args(&["--php-threads", "3"])) else {
            panic!("not parsed");
        };
        assert_eq!(cfg.php_threads, 3);
        let Ok(Parsed::Run(cfg)) = Config::from_args(&args(&["--php-threads", "100000"])) else {
            panic!("not parsed");
        };
        assert_eq!(cfg.php_threads, php_memlimit::MAX_THREADS);
        assert_eq!(
            default_php_threads(),
            cpus().clamp(1, php_memlimit::MAX_THREADS)
        );
        assert_eq!(Config::default().network_threads, cpus());
        assert_eq!(Config::default().queue, 512);
    }

    #[test]
    fn bad_options_are_refused() {
        assert!(Config::from_args(&args(&["--nope"])).is_err());
        assert!(Config::from_args(&args(&["--queue", "0"])).is_err());
        assert!(Config::from_args(&args(&["-l", "nowhere"])).is_err());
        assert!(Config::from_args(&args(&["-t"])).is_err());
        assert!(Config::from_args(&args(&["-t", "/no/such/dir/here"])).is_err());
        assert!(Config::from_args(&args(&["--worker", "/no/such/worker.php"])).is_err());
        assert!(Config::from_args(&args(&["--max-requests", "x"])).is_err());
        assert!(Config::from_args(&args(&["--server-name", ""])).is_err());
        assert!(Config::from_args(&args(&["--server-name", "a\nb"])).is_err());
        assert!(matches!(
            Config::from_args(&args(&["--help"])),
            Ok(Parsed::Help)
        ));
    }

    #[test]
    fn network_cache_and_tls_options_are_delegated() {
        let Ok(Parsed::Run(cfg)) = Config::from_args(&args(&[
            "--no-reuse-port",
            "--backlog",
            "512",
            "--response-cache",
            "0",
            "--h2-max-streams",
            "50",
        ])) else {
            panic!("not parsed");
        };
        assert!(!cfg.net.reuse_port);
        assert_eq!(cfg.net.backlog, 512);
        assert_eq!(cfg.cache.budget, 0);
        assert_eq!(cfg.tuning.h2_max_streams, Some(50));
        assert!(!cfg.tls.enabled());
        // A value an option needs is still reported missing.
        assert!(Config::from_args(&args(&["--backlog"])).is_err());
        // A key alone has no certificate to go with.
        assert!(Config::from_args(&args(&["--tls-key", "k.pem"])).is_err());
        assert!(usage().contains("--tls-cert"));
        assert!(usage().contains("--response-cache"));
        assert!(usage().contains("--secure"));
    }

    #[test]
    fn secure_flag_sets_https_defaults_and_respects_overrides() {
        let Ok(Parsed::Run(cfg)) = Config::from_args(&args(&["--secure"])) else {
            panic!("not parsed");
        };
        assert!(cfg.secure);
        assert_eq!(
            cfg.listen,
            SocketAddr::from(([127, 0, 0, 1], default_secure_port()))
        );
        assert_eq!(cfg.tls.cert, Some(PathBuf::from("cert.pem")));
        assert_eq!(cfg.tls.key, Some(PathBuf::from("key.pem")));

        let Ok(Parsed::Run(cfg)) = Config::from_args(&args(&[
            "--secure",
            "-l",
            "127.0.0.1:8443",
            "--tls-cert",
            "my.crt",
            "--tls-key",
            "my.key",
        ])) else {
            panic!("not parsed");
        };
        assert!(cfg.secure);
        assert_eq!(cfg.listen, SocketAddr::from(([127, 0, 0, 1], 8443)));
        assert_eq!(cfg.tls.cert, Some(PathBuf::from("my.crt")));
        assert_eq!(cfg.tls.key, Some(PathBuf::from("my.key")));
    }
}
