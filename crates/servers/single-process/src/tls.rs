// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! TLS on the network threads, with rustls (the `ring` provider) behind the
//! `tls` cargo feature: `--tls-cert FILE --tls-key FILE` (PEM; the key may be
//! in the certificate file) turn every connection into a TLS connection,
//! negotiating `h2` or `http/1.1` by ALPN. Sessions resume by tickets
//! (rotated keys, `Ticketer`) and by an in-memory cache of session ids
//! (`--tls-session-cache N`).
//!
//! PHP sees `HTTPS=on` and `REQUEST_SCHEME=https` ([`mark_https`]). Over TLS
//! a static file is written through the TLS stream: `sendfile(2)` would
//! skip the encryption, so the zero-copy path is off ([`is_secure`]).
//!
//! Without the feature the options are still read, but giving a certificate
//! is an error: the server never silently serves plain text where TLS was
//! asked for.

use http::request::Parts;
use std::path::{Path, PathBuf};

/// What `--help` says about these options.
pub const USAGE: &str =
    "      --tls-cert FILE       serve TLS (HTTP/1.1 and HTTP/2 by ALPN) with this
                            PEM certificate chain (needs the tls feature)
      --tls-key FILE        the PEM private key (default: the --tls-cert file)
      --tls-no-h2           offer only http/1.1 by ALPN
      --tls-no-tickets      no session tickets (resumption by id only)
      --tls-session-cache N sessions kept for resumption by id (default 4096)
";

/// The TLS options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsConfig {
    /// The certificate chain file.
    pub cert: Option<PathBuf>,
    /// The private key file; the certificate file when `None`.
    pub key: Option<PathBuf>,
    /// Offer `h2` by ALPN.
    pub h2: bool,
    /// Issue session tickets.
    pub tickets: bool,
    /// How many sessions the id cache keeps (0: none).
    pub session_cache: usize,
}

impl Default for TlsConfig {
    fn default() -> Self {
        TlsConfig {
            cert: None,
            key: None,
            h2: true,
            tickets: true,
            session_cache: 4096,
        }
    }
}

impl TlsConfig {
    /// Takes `name` (with its value from `value`) when it is one of these
    /// options; `Ok(false)` when it is not.
    ///
    /// # Errors
    /// A message for a missing or invalid value.
    pub fn option(
        &mut self,
        name: &str,
        value: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<bool, String> {
        match name {
            "--tls-cert" => self.cert = Some(PathBuf::from(value()?)),
            "--tls-key" => self.key = Some(PathBuf::from(value()?)),
            "--tls-no-h2" => self.h2 = false,
            "--tls-no-tickets" => self.tickets = false,
            "--tls-session-cache" => {
                let v = value()?;
                self.session_cache = v
                    .parse()
                    .map_err(|_| format!("{name} needs a number, got {v}"))?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Whether the server speaks TLS.
    pub fn enabled(&self) -> bool {
        self.cert.is_some()
    }

    /// The options are consistent.
    ///
    /// # Errors
    /// A key without a certificate; a certificate in a build without the
    /// `tls` feature.
    pub fn validate(&self) -> Result<(), String> {
        if self.cert.is_none() && self.key.is_some() {
            return Err("--tls-key needs --tls-cert".to_string());
        }
        if self.enabled() && !cfg!(feature = "tls") {
            return Err(
                "--tls-cert: this build has no TLS (build with the tls feature)".to_string(),
            );
        }
        Ok(())
    }
}

/// Ensures the certificate and key files configured in `cfg` exist, generating
/// a self-signed certificate via `openssl` (after printing the exact command)
/// when either file is missing.
///
/// The pair is generated in a directory of its own (mode 0700) beside the
/// key, then renamed into place: whatever was planted where a file goes is
/// replaced, never written through. A symbolic link there is refused, as
/// root writing through one to its target (`--secure` picks port 443 as
/// root, in the working directory) is the pattern of nginx's
/// CVE-2016-1247.
///
/// # Errors
/// Returns an error if a destination is a symbolic link, the staging
/// directory cannot be made, `openssl` cannot be executed or exits with a
/// non-zero status, or the files cannot be moved into place.
pub fn ensure_self_signed(cfg: &TlsConfig) -> Result<(), String> {
    let Some(cert) = cfg.cert.as_deref() else {
        return Ok(());
    };
    let key = cfg.key.as_deref().unwrap_or(cert);
    if cert.is_file() && key.is_file() {
        return Ok(());
    }
    for p in [cert, key] {
        if p.symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
        {
            return Err(format!(
                "refusing to generate {}: it is a symbolic link",
                p.display()
            ));
        }
    }
    let dir_of = |p: &Path| {
        p.parent()
            .filter(|d| !d.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
    };
    for p in [cert, key] {
        let _ = std::fs::create_dir_all(dir_of(p));
    }
    let staging = staging_dir(&dir_of(key))?;
    let result = generate_into(&staging, cert, key);
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// A new directory under `parent` that only this user can enter.
fn staging_dir(parent: &Path) -> Result<PathBuf, String> {
    use std::os::unix::fs::DirBuilderExt;
    let mut last = None;
    for attempt in 0..16u32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let dir = parent.join(format!(
            ".php-server-tls-{}-{nanos}-{attempt}",
            std::process::id()
        ));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) => last = Some(e),
        }
    }
    Err(format!(
        "cannot make a directory in {} for the new key: {}",
        parent.display(),
        last.map_or_else(String::new, |e| e.to_string())
    ))
}

/// Runs `openssl` to make the pair in `staging`, then moves it to `cert`
/// and `key` (one file holding both when they are the same path).
fn generate_into(staging: &Path, cert: &Path, key: &Path) -> Result<(), String> {
    let (new_key, new_cert) = (staging.join("key.pem"), staging.join("cert.pem"));
    let cert_s = new_cert.to_string_lossy();
    let key_s = new_key.to_string_lossy();
    let args = [
        "req",
        "-x509",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:prime256v1",
        "-nodes",
        "-days",
        "365",
        "-subj",
        "/CN=localhost",
        "-addext",
        "subjectAltName=DNS:localhost,IP:127.0.0.1",
        "-keyout",
        key_s.as_ref(),
        "-out",
        cert_s.as_ref(),
    ];
    eprintln!(
        "php-server: default TLS cert/key not found; generating self-signed certificate \
         for {} and {}:\n  openssl {}",
        cert.display(),
        key.display(),
        args.join(" ")
    );
    let output = std::process::Command::new("openssl")
        .args(args)
        .output()
        .map_err(|e| format!("failed to run openssl: {e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "openssl failed ({}): {}",
            output.status,
            err.trim()
        ));
    }
    let place = |from: &Path, to: &Path| {
        std::fs::rename(from, to).map_err(|e| format!("cannot move into {}: {e}", to.display()))
    };
    if cert == key {
        let mut both = std::fs::read(&new_key).map_err(|e| e.to_string())?;
        both.extend(std::fs::read(&new_cert).map_err(|e| e.to_string())?);
        std::fs::write(&new_key, both).map_err(|e| e.to_string())?;
        return place(&new_key, key);
    }
    place(&new_key, key)?;
    place(&new_cert, cert)
}

/// A request extension marking a request that came in over TLS.
#[derive(Debug, Clone, Copy)]
pub struct Secure;

/// Whether the request came in over TLS.
pub fn is_secure(parts: &Parts) -> bool {
    parts.extensions.get::<Secure>().is_some()
}

/// Sets the CGI variables of a TLS request: `REQUEST_SCHEME=https` and
/// `HTTPS=on` (as nginx's `fastcgi_param HTTPS $https if_not_empty`).
pub fn mark_https(vars: &mut Vec<(Vec<u8>, Vec<u8>)>) {
    match vars.iter_mut().find(|(k, _)| k == b"REQUEST_SCHEME") {
        Some((_, v)) => *v = b"https".to_vec(),
        None => vars.push((b"REQUEST_SCHEME".to_vec(), b"https".to_vec())),
    }
    if !vars.iter().any(|(k, _)| k == b"HTTPS") {
        vars.push((b"HTTPS".to_vec(), b"on".to_vec()));
    }
}

#[cfg(feature = "tls")]
pub use enabled::{is_h2, Acceptor, Stream};

#[cfg(not(feature = "tls"))]
pub use disabled::{is_h2, Acceptor, Stream};

#[cfg(feature = "tls")]
mod enabled {
    use super::TlsConfig;
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    use std::io;
    use std::path::Path;
    use std::sync::Arc;
    use tokio::net::TcpStream;

    /// The TLS stream of an accepted connection.
    pub type Stream = tokio_rustls::server::TlsStream<TcpStream>;

    /// Whether ALPN negotiated HTTP/2 (`h2`) on `stream`.
    pub fn is_h2(stream: &Stream) -> bool {
        stream.get_ref().1.alpn_protocol() == Some(b"h2")
    }

    /// Performs the TLS handshake of accepted connections.
    #[derive(Clone)]
    pub struct Acceptor(tokio_rustls::TlsAcceptor);

    impl std::fmt::Debug for Acceptor {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Acceptor")
        }
    }

    fn certs(path: &Path) -> Result<Vec<CertificateDer<'static>>, String> {
        let chain = CertificateDer::pem_file_iter(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if chain.is_empty() {
            return Err(format!("{}: no certificate found", path.display()));
        }
        Ok(chain)
    }

    fn key(path: &Path) -> Result<PrivateKeyDer<'static>, String> {
        PrivateKeyDer::from_pem_file(path).map_err(|e| format!("{}: {e}", path.display()))
    }

    impl Acceptor {
        /// The acceptor for `cfg`, or `None` when TLS is not asked for.
        ///
        /// # Errors
        /// A message when a file cannot be read or holds no usable
        /// certificate or key, or the key does not match the certificate.
        pub fn new(cfg: &TlsConfig) -> Result<Option<Acceptor>, String> {
            let Some(cert_path) = &cfg.cert else {
                return Ok(None);
            };
            let chain = certs(cert_path)?;
            let key = key(cfg.key.as_ref().unwrap_or(cert_path))?;
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let mut server = rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(|e| e.to_string())?
                .with_no_client_auth()
                .with_single_cert(chain, key)
                .map_err(|e| format!("--tls-cert/--tls-key: {e}"))?;
            server.alpn_protocols = if cfg.h2 {
                vec![b"h2".to_vec(), b"http/1.1".to_vec()]
            } else {
                vec![b"http/1.1".to_vec()]
            };
            if cfg.tickets {
                server.ticketer =
                    rustls::crypto::ring::Ticketer::new().map_err(|e| e.to_string())?;
            }
            if cfg.session_cache > 0 {
                server.session_storage =
                    rustls::server::ServerSessionMemoryCache::new(cfg.session_cache);
            } else {
                server.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
            }
            Ok(Some(Acceptor(tokio_rustls::TlsAcceptor::from(Arc::new(
                server,
            )))))
        }

        /// Runs the handshake on `stream`.
        ///
        /// # Errors
        /// The I/O or TLS error that ended the handshake.
        pub async fn accept(&self, stream: TcpStream) -> io::Result<Stream> {
            self.0.accept(stream).await
        }
    }
}

#[cfg(not(feature = "tls"))]
mod disabled {
    use super::TlsConfig;
    use std::io;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
    use tokio::net::TcpStream;

    /// There is no TLS stream in this build.
    #[derive(Debug)]
    pub enum Stream {}

    /// Never called: there is no TLS stream in this build.
    pub fn is_h2(stream: &Stream) -> bool {
        match *stream {}
    }

    /// There is no TLS in this build: no acceptor exists.
    #[derive(Debug, Clone)]
    pub enum Acceptor {}

    impl Acceptor {
        /// `None` unless a certificate was given, which is an error here.
        ///
        /// # Errors
        /// A certificate was given, and this build has no TLS.
        pub fn new(cfg: &TlsConfig) -> Result<Option<Acceptor>, String> {
            cfg.validate().map(|()| None)
        }

        /// Never called: there is no acceptor.
        ///
        /// # Errors
        /// Never.
        pub async fn accept(&self, _stream: TcpStream) -> io::Result<Stream> {
            match *self {}
        }
    }

    impl AsyncRead for Stream {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            match *self {}
        }
    }

    impl AsyncWrite for Stream {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &[u8],
        ) -> Poll<io::Result<usize>> {
            match *self {}
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            match *self {}
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            match *self {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(cfg: &mut TlsConfig, name: &str, v: &str) -> Result<bool, String> {
        let v = v.to_string();
        cfg.option(name, &mut || Ok(v.clone()))
    }

    #[test]
    fn options_are_read() {
        let mut c = TlsConfig::default();
        assert!(!c.enabled());
        assert_eq!(run(&mut c, "--tls-cert", "/a.pem"), Ok(true));
        assert_eq!(run(&mut c, "--tls-key", "/k.pem"), Ok(true));
        assert_eq!(run(&mut c, "--tls-no-h2", ""), Ok(true));
        assert_eq!(run(&mut c, "--tls-no-tickets", ""), Ok(true));
        assert_eq!(run(&mut c, "--tls-session-cache", "10"), Ok(true));
        assert!(c.enabled() && !c.h2 && !c.tickets);
        assert_eq!(c.cert, Some(PathBuf::from("/a.pem")));
        assert_eq!(c.key, Some(PathBuf::from("/k.pem")));
        assert_eq!(c.session_cache, 10);
        assert!(run(&mut c, "--tls-session-cache", "x").is_err());
        assert_eq!(run(&mut c, "--nope", ""), Ok(false));
    }

    #[test]
    fn a_key_alone_is_refused() {
        let c = TlsConfig {
            key: Some(PathBuf::from("/k.pem")),
            ..TlsConfig::default()
        };
        assert!(c.validate().is_err());
        assert!(TlsConfig::default().validate().is_ok());
    }

    #[test]
    fn https_variables_replace_the_scheme() {
        let mut vars = vec![(b"REQUEST_SCHEME".to_vec(), b"http".to_vec())];
        mark_https(&mut vars);
        assert!(vars.contains(&(b"REQUEST_SCHEME".to_vec(), b"https".to_vec())));
        assert!(vars.contains(&(b"HTTPS".to_vec(), b"on".to_vec())));
        mark_https(&mut vars);
        assert_eq!(vars.iter().filter(|(k, _)| k == b"HTTPS").count(), 1);
        assert_eq!(vars.len(), 2);
    }

    #[test]
    fn a_request_is_secure_by_its_extension() {
        let (mut parts, ()) = http::Request::new(()).into_parts();
        assert!(!is_secure(&parts));
        parts.extensions.insert(Secure);
        assert!(is_secure(&parts));
    }

    #[cfg(feature = "tls")]
    #[test]
    fn a_missing_file_is_an_error_and_no_cert_is_no_acceptor() {
        assert!(Acceptor::new(&TlsConfig::default()).unwrap().is_none());
        let c = TlsConfig {
            cert: Some(PathBuf::from("/nonexistent/cert.pem")),
            ..TlsConfig::default()
        };
        assert!(Acceptor::new(&c).is_err());
    }

    /// A certificate made by the `openssl` tool (skipped when it is absent)
    /// loads, and an unrelated key does not match it.
    #[cfg(feature = "tls")]
    #[test]
    fn a_generated_certificate_loads() {
        let dir = std::env::temp_dir().join(format!("php-server-tls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
        let made = std::process::Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:prime256v1",
            ])
            .args(["-nodes", "-days", "1", "-subj", "/CN=localhost"])
            .arg("-keyout")
            .arg(&key)
            .arg("-out")
            .arg(&cert)
            .output();
        if made.is_ok_and(|o| o.status.success()) {
            let c = TlsConfig {
                cert: Some(cert.clone()),
                key: Some(key.clone()),
                ..TlsConfig::default()
            };
            assert!(Acceptor::new(&c).unwrap().is_some());
            // The key in the certificate file only: no key found there.
            let c = TlsConfig {
                cert: Some(cert),
                ..TlsConfig::default()
            };
            assert!(Acceptor::new(&c).is_err());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "tls")]
    #[test]
    fn ensure_self_signed_generates_when_missing_and_reuses_when_present() {
        let dir = std::env::temp_dir().join(format!("php-server-secure-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
        let c = TlsConfig {
            cert: Some(cert.clone()),
            key: Some(key.clone()),
            ..TlsConfig::default()
        };
        if ensure_self_signed(&c).is_ok() {
            assert!(cert.is_file() && key.is_file());
            let first = std::fs::read(&cert).unwrap();
            assert!(Acceptor::new(&c).unwrap().is_some());
            // Second call sees the existing files and leaves them untouched.
            ensure_self_signed(&c).unwrap();
            assert_eq!(std::fs::read(&cert).unwrap(), first);
            let mode = std::os::unix::fs::PermissionsExt::mode(
                &std::fs::metadata(&key).unwrap().permissions(),
            );
            assert_eq!(mode & 0o077, 0, "the key is for its owner only");
            let left: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
            assert_eq!(left.len(), 2, "no staging directory is left behind");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_planted_link_is_not_written_through() {
        let dir = std::env::temp_dir().join(format!("php-server-planted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let victim = dir.join("victim");
        std::fs::write(&victim, b"precious").unwrap();
        let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
        std::os::unix::fs::symlink(&victim, &key).unwrap();
        let c = TlsConfig {
            cert: Some(cert.clone()),
            key: Some(key.clone()),
            ..TlsConfig::default()
        };
        let e = ensure_self_signed(&c).unwrap_err();
        assert!(e.contains("symbolic link"), "{e}");
        assert_eq!(std::fs::read(&victim).unwrap(), b"precious");
        assert!(!cert.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
