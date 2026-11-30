// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The server's configuration, from its command line for now (the plan's
//! TOML file comes with the listeners and TLS).

use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::PathBuf;

/// What `--help` prints.
pub const USAGE: &str = "\
usage: php-server [options]

  -l, --listen ADDR:PORT    address to listen on (default 127.0.0.1:8080)
  -t, --docroot DIR         document root (default: the current directory)
  -d NAME=VALUE             an INI setting (repeatable)
      --front-controller F  script for paths that are no file (default index.php;
                            'none' answers 404 instead)
      --php-threads N       PHP threads (default: available CPUs - 1; one until
                            the engine runs a VM per thread)
      --network-threads N   network threads (default: available CPUs / 8, at least 1)
      --queue N             requests waiting for a PHP thread before 503 (default 64)
      --max-body BYTES      largest request body (default 64 MiB; 413 above it)
      --static-max BYTES    largest file kept in memory (default 16 MiB; larger
                            ones stream from disk)
      --static-cache BYTES  memory for static files in all (default 128 MiB)
  -h, --help                this text
";

/// The configuration.
#[derive(Debug, Clone)]
pub struct Config {
    /// The address to listen on.
    pub listen: SocketAddr,
    /// The document root, absolute.
    pub document_root: PathBuf,
    /// The script, relative to the document root, for a path that is no
    /// file (`try_files $uri /index.php` in an nginx site); `None` for 404.
    pub front_controller: Option<String>,
    /// The PHP threads asked for. The server starts one until the engine
    /// runs a VM per thread (`SERVER_PLAN.md` step 1): two VMs at once would
    /// share process-wide state (the working directory, the environment,
    /// the request heap of `php-memlimit`).
    pub php_threads: usize,
    /// The tokio runtime's worker threads.
    pub network_threads: usize,
    /// Requests that may wait for a PHP thread; one more is answered 503.
    pub queue: usize,
    /// The largest request body.
    pub max_body: usize,
    /// The largest file the static cache keeps in memory.
    pub static_max: u64,
    /// The bytes the static cache keeps in all.
    pub static_cache: u64,
    /// `-d` settings, after the SAPI's defaults.
    pub ini: Vec<(String, String)>,
}

/// The command line's outcome.
#[derive(Debug)]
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

impl Default for Config {
    fn default() -> Self {
        Config {
            listen: SocketAddr::from(([127, 0, 0, 1], 8080)),
            document_root: PathBuf::from("."),
            front_controller: Some("index.php".to_string()),
            php_threads: cpus().saturating_sub(1).max(1),
            network_threads: (cpus() / 8).max(1),
            queue: 64,
            max_body: 64 << 20,
            static_max: 16 << 20,
            static_cache: 128 << 20,
            ini: Vec::new(),
        }
    }
}

impl Config {
    /// Parses the command line (without the program name).
    ///
    /// # Errors
    /// A message for an unknown option, a missing or invalid value, or a
    /// document root that does not exist.
    pub fn from_args(args: &[OsString]) -> Result<Parsed, String> {
        let mut cfg = Config::default();
        let mut it = args.iter().map(|a| a.to_string_lossy().into_owned());
        while let Some(arg) = it.next() {
            let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
            match arg.as_str() {
                "-h" | "--help" => return Ok(Parsed::Help),
                "-l" | "--listen" => {
                    let v = value(&arg)?;
                    cfg.listen = v.parse().map_err(|_| format!("invalid address: {v}"))?;
                }
                "-t" | "--docroot" => cfg.document_root = PathBuf::from(value(&arg)?),
                "-d" => {
                    let v = value(&arg)?;
                    let (k, val) = v.split_once('=').unwrap_or((v.as_str(), "1"));
                    cfg.ini.push((k.to_string(), val.to_string()));
                }
                "--front-controller" => {
                    let v = value(&arg)?;
                    cfg.front_controller = (v != "none").then_some(v);
                }
                "--php-threads" => cfg.php_threads = count(&arg, &value(&arg)?)?,
                "--network-threads" => cfg.network_threads = count(&arg, &value(&arg)?)?,
                "--queue" => cfg.queue = count(&arg, &value(&arg)?)?,
                "--max-body" => cfg.max_body = count(&arg, &value(&arg)?)?,
                "--static-max" => {
                    cfg.static_max = u64::try_from(count(&arg, &value(&arg)?)?).unwrap_or(u64::MAX);
                }
                "--static-cache" => {
                    cfg.static_cache =
                        u64::try_from(count(&arg, &value(&arg)?)?).unwrap_or(u64::MAX);
                }
                other => return Err(format!("unknown option: {other}")),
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
        Ok(Parsed::Run(cfg))
    }
}

/// A count of at least 1.
fn count(name: &str, v: &str) -> Result<usize, String> {
    match v.parse::<usize>() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(format!("{name} needs a positive number, got {v}")),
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
            "--front-controller",
            "none",
            "--static-cache",
            "1000",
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
        assert_eq!(cfg.front_controller, None);
        assert_eq!(cfg.static_cache, 1000);
        assert_eq!(cfg.static_max, 16 << 20);
    }

    #[test]
    fn bad_options_are_refused() {
        assert!(Config::from_args(&args(&["--nope"])).is_err());
        assert!(Config::from_args(&args(&["--queue", "0"])).is_err());
        assert!(Config::from_args(&args(&["-l", "nowhere"])).is_err());
        assert!(Config::from_args(&args(&["-t"])).is_err());
        assert!(Config::from_args(&args(&["-t", "/no/such/dir/here"])).is_err());
        assert!(matches!(
            Config::from_args(&args(&["--help"])),
            Ok(Parsed::Help)
        ));
    }
}
