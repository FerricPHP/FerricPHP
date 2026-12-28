// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The rustls client against a libssl server in this process: every suite
//! and group it offers, verification, SNI and ALPN as libssl sees them.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use openssl::asn1::Asn1Time;
use openssl::bn::BigNum;
use openssl::ec::{EcGroup, EcKey};
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkey::{PKey, Private};
use openssl::rsa::Rsa;
use openssl::ssl::{AlpnError, NameType, Ssl, SslContextBuilder, SslMethod, SslVersion};
use openssl::x509::{X509NameBuilder, X509};

use super::{
    ClientCtx, ClientOptions, Code, Error, ServerCtx, ServerOptions, Stream, Trust, TrustStore,
    VerifySettings,
};

fn rsa_key() -> PKey<Private> {
    PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap()
}

fn ec_key() -> PKey<Private> {
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
    PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap()
}

fn self_signed(key: &PKey<Private>, cn: &str) -> X509 {
    let mut name = X509NameBuilder::new().unwrap();
    name.append_entry_by_text("CN", cn).unwrap();
    let name = name.build();
    let mut b = X509::builder().unwrap();
    b.set_version(2).unwrap();
    let serial = BigNum::from_u32(1).unwrap().to_asn1_integer().unwrap();
    b.set_serial_number(&serial).unwrap();
    b.set_subject_name(&name).unwrap();
    b.set_issuer_name(&name).unwrap();
    b.set_pubkey(key).unwrap();
    b.set_not_before(&Asn1Time::days_from_now(0).unwrap())
        .unwrap();
    b.set_not_after(&Asn1Time::days_from_now(30).unwrap())
        .unwrap();
    b.sign(key, MessageDigest::sha256()).unwrap();
    b.build()
}

/// What the server saw of a connection.
#[derive(Debug, Default)]
struct Seen {
    cipher: Option<String>,
    version: Option<String>,
    sni: Option<String>,
}

/// A libssl server for one connection: echoes 5 bytes.
fn server(
    cert: &X509,
    key: &PKey<Private>,
    setup: impl FnOnce(&mut SslContextBuilder),
) -> (u16, JoinHandle<Option<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut b = SslContextBuilder::new(SslMethod::tls_server()).unwrap();
    b.set_certificate(cert).unwrap();
    b.set_private_key(key).unwrap();
    let sni = Arc::new(Mutex::new(None));
    let seen_sni = sni.clone();
    b.set_servername_callback(move |ssl, _| {
        *seen_sni.lock().unwrap() = ssl.servername(NameType::HOST_NAME).map(str::to_string);
        Ok(())
    });
    setup(&mut b);
    let ctx = b.build();
    let h = std::thread::spawn(move || {
        let (sock, _) = listener.accept().ok()?;
        sock.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
        let mut s = Ssl::new(&ctx).ok()?.accept(sock).ok()?;
        let seen = Seen {
            cipher: s.ssl().current_cipher().map(|c| c.name().to_string()),
            version: Some(s.ssl().version_str().to_string()),
            sni: sni.lock().unwrap().clone(),
        };
        let mut buf = [0u8; 5];
        s.read_exact(&mut buf).ok()?;
        s.write_all(&buf).ok()?;
        let _ = s.shutdown();
        Some(seen)
    });
    (port, h)
}

/// Repeats a non-blocking call until it stops wanting I/O.
fn drive<T>(mut f: impl FnMut() -> Result<T, Error>) -> Result<T, Error> {
    let start = Instant::now();
    loop {
        match f() {
            Err(e)
                if matches!(e.code, Code::WantRead | Code::WantWrite)
                    && start.elapsed() < Duration::from_secs(10) =>
            {
                std::thread::sleep(Duration::from_millis(1));
            }
            r => return r,
        }
    }
}

fn connect(port: u16, ctx: &ClientCtx, sni: Option<&str>) -> Stream {
    let sock = TcpStream::connect(("127.0.0.1", port)).unwrap();
    sock.set_nonblocking(true).unwrap();
    Stream::client(ctx, sni, sock).unwrap()
}

/// Handshake, echo, close.
fn echo(s: &mut Stream) -> Result<(), Error> {
    drive(|| s.connect())?;
    drive(|| s.write(b"hello"))?;
    let mut got = Vec::new();
    while got.len() < 5 {
        let mut buf = [0u8; 16];
        let n = drive(|| s.read(&mut buf))?;
        got.extend_from_slice(&buf[..n]);
    }
    assert_eq!(got, b"hello");
    s.shutdown();
    Ok(())
}

fn plain_ctx(alpn: Vec<Vec<u8>>) -> ClientCtx {
    ClientCtx::new(ClientOptions {
        alpn,
        verify: None,
        tls12: true,
        tls13: true,
        ..ClientOptions::default()
    })
    .unwrap()
}

fn temp_pem(name: &str, cert: &X509) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("rtls-{}-{name}.pem", std::process::id()));
    std::fs::write(&p, cert.to_pem().unwrap()).unwrap();
    p
}

#[test]
fn every_suite_against_libssl() {
    let (rsa, ec) = (rsa_key(), ec_key());
    let (rsa_cert, ec_cert) = (self_signed(&rsa, "rsa.test"), self_signed(&ec, "ec.test"));
    let tls13 = [
        ("TLS_AES_256_GCM_SHA384", 256),
        ("TLS_CHACHA20_POLY1305_SHA256", 256),
        ("TLS_AES_128_GCM_SHA256", 128),
    ];
    for (name, bits) in tls13 {
        let (port, h) = server(&rsa_cert, &rsa, |b| {
            b.set_ciphersuites(name).unwrap();
            b.set_min_proto_version(Some(SslVersion::TLS1_3)).unwrap();
        });
        let mut s = connect(port, &plain_ctx(Vec::new()), None);
        echo(&mut s).unwrap();
        assert_eq!(s.cipher(), Some((name, bits, "TLSv1.3")), "{name}");
        assert_eq!(s.version_str(), "TLSv1.3");
        let seen = h.join().unwrap().unwrap();
        assert_eq!(seen.cipher.as_deref(), Some(name));
    }
    let tls12 = [
        ("ECDHE-RSA-AES128-GCM-SHA256", 128, true),
        ("ECDHE-ECDSA-AES128-GCM-SHA256", 128, false),
        ("ECDHE-RSA-AES256-GCM-SHA384", 256, true),
        ("ECDHE-ECDSA-AES256-GCM-SHA384", 256, false),
        ("ECDHE-ECDSA-CHACHA20-POLY1305", 256, false),
        ("ECDHE-RSA-CHACHA20-POLY1305", 256, true),
    ];
    for (name, bits, is_rsa) in tls12 {
        let (cert, key) = if is_rsa {
            (&rsa_cert, &rsa)
        } else {
            (&ec_cert, &ec)
        };
        let (port, h) = server(cert, key, |b| {
            b.set_cipher_list(name).unwrap();
            b.set_max_proto_version(Some(SslVersion::TLS1_2)).unwrap();
        });
        let mut s = connect(port, &plain_ctx(Vec::new()), None);
        echo(&mut s).unwrap();
        assert_eq!(s.cipher(), Some((name, bits, "TLSv1.2")), "{name}");
        let seen = h.join().unwrap().unwrap();
        assert_eq!(seen.cipher.as_deref(), Some(name));
        assert_eq!(seen.version.as_deref(), Some("TLSv1.2"));
    }
}

#[test]
fn every_group_against_libssl() {
    let rsa = rsa_key();
    let cert = self_signed(&rsa, "rsa.test");
    // The key share is X25519's: the others take a HelloRetryRequest.
    for group in ["X25519", "P-256", "X448", "P-521", "P-384"] {
        for max in [SslVersion::TLS1_3, SslVersion::TLS1_2] {
            let (port, h) = server(&cert, &rsa, |b| {
                b.set_groups_list(group).unwrap();
                b.set_max_proto_version(Some(max)).unwrap();
            });
            let mut s = connect(port, &plain_ctx(Vec::new()), None);
            echo(&mut s).unwrap_or_else(|e| panic!("{group}: {:?}", e.lines()));
            assert!(h.join().unwrap().is_some(), "{group}");
        }
    }
}

#[test]
fn sni_and_alpn_as_libssl_sees_them() {
    let rsa = rsa_key();
    let cert = self_signed(&rsa, "rsa.test");
    let (port, h) = server(&cert, &rsa, |b| {
        b.set_alpn_select_callback(|_, client| {
            openssl::ssl::select_next_proto(b"\x02h2", client).ok_or(AlpnError::NOACK)
        });
    });
    let ctx = plain_ctx(vec![b"http/1.1".to_vec(), b"h2".to_vec()]);
    let mut s = connect(port, &ctx, Some("Name.Example"));
    echo(&mut s).unwrap();
    assert_eq!(s.alpn(), Some(&b"h2"[..]));
    assert!(!s.session_reused());
    let seen = h.join().unwrap().unwrap();
    assert_eq!(seen.sni.as_deref(), Some("Name.Example"));
    // An address sends no SNI.
    let (port, h) = server(&cert, &rsa, |_| {});
    let mut s = connect(port, &plain_ctx(Vec::new()), Some("127.0.0.1"));
    echo(&mut s).unwrap();
    assert_eq!(s.alpn(), None);
    assert_eq!(h.join().unwrap().unwrap().sni, None);
    assert!(super::sends_sni("a.example"));
    assert!(!super::sends_sni("a.example."));
    assert!(!super::sends_sni("127.0.0.1"));
    assert!(!super::sends_sni("::1"));
}

fn verify_ctx(cafile: &std::path::Path, allow_self_signed: bool) -> ClientCtx {
    let trust = Trust {
        cafile: Some(cafile.to_string_lossy().into_owned().into_bytes()),
        capath: None,
    };
    ClientCtx::new(ClientOptions {
        alpn: Vec::new(),
        verify: Some((
            VerifySettings {
                allow_self_signed,
                depth: 9,
            },
            TrustStore::load(trust).unwrap(),
        )),
        tls12: true,
        tls13: true,
        ..ClientOptions::default()
    })
    .unwrap()
}

#[test]
fn verification_as_libssl_reports_it() {
    let rsa = rsa_key();
    let cert = self_signed(&rsa, "rsa.test");
    let other = self_signed(&rsa_key(), "other.test");
    let trusted = temp_pem("trusted", &cert);
    let untrusted = temp_pem("untrusted", &other);

    // The peer is the trust anchor.
    let (port, h) = server(&cert, &rsa, |_| {});
    let mut s = connect(port, &verify_ctx(&trusted, false), None);
    echo(&mut s).unwrap();
    assert_eq!(s.verify_result(), 0);
    assert_eq!(s.peer_chain(), vec![cert.to_der().unwrap()]);
    assert!(h.join().unwrap().is_some());

    // Not trusted: X509_V_ERR_DEPTH_ZERO_SELF_SIGNED_CERT, then
    // SSL_R_CERTIFICATE_VERIFY_FAILED, and libssl's server reads the
    // alert (bad_certificate).
    let (port, h) = server(&cert, &rsa, |_| {});
    let mut s = connect(port, &verify_ctx(&untrusted, false), None);
    let e = echo(&mut s).unwrap_err();
    assert_eq!(e.code, Code::Ssl);
    assert_eq!(e.errors, vec![0x0A00_0086]);
    assert_eq!(
        e.lines(),
        vec!["error:0A000086:SSL routines::certificate verify failed".to_string()]
    );
    assert_eq!(s.verify_result(), 18);
    assert_eq!(s.peer_chain(), vec![cert.to_der().unwrap()]);
    assert!(h.join().unwrap().is_none());
    // A later call reports the same failure.
    assert_eq!(drive(|| s.connect()).unwrap_err().errors, vec![0x0A00_0086]);

    // allow_self_signed: the callback accepts, the result stays.
    let (port, h) = server(&cert, &rsa, |_| {});
    let mut s = connect(port, &verify_ctx(&untrusted, true), None);
    echo(&mut s).unwrap();
    assert_eq!(s.verify_result(), 18);
    assert!(h.join().unwrap().is_some());

    let _ = std::fs::remove_file(trusted);
    let _ = std::fs::remove_file(untrusted);
}

#[test]
fn peer_close_reads_as_zero_return() {
    let rsa = rsa_key();
    let cert = self_signed(&rsa, "rsa.test");
    let (port, h) = server(&cert, &rsa, |_| {});
    let mut s = connect(port, &plain_ctx(Vec::new()), None);
    echo(&mut s).unwrap();
    assert!(h.join().unwrap().is_some());
    // The server sent close_notify and closed.
    let mut buf = [0u8; 4];
    let e = drive(|| s.read(&mut buf)).unwrap_err();
    assert_eq!(e.code, Code::ZeroReturn);
}

/// Sets a socket's `SO_SNDBUF` or `SO_RCVBUF` to the smallest size.
fn small_buffer(fd: &impl AsRawFd, opt: libc::c_int) {
    let size: libc::c_int = 1;
    let len = libc::socklen_t::try_from(std::mem::size_of::<libc::c_int>()).unwrap();
    // SAFETY: setsockopt on a live socket, with an int option value and
    // its size.
    let rc = unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            opt,
            (&raw const size).cast(),
            len,
        )
    };
    assert_eq!(rc, 0);
}

#[test]
fn a_write_that_blocks_is_retried_to_the_end() {
    const LEN: usize = 1 << 20;
    let rsa = rsa_key();
    let cert = self_signed(&rsa, "rsa.test");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut b = SslContextBuilder::new(SslMethod::tls_server()).unwrap();
    b.set_certificate(&cert).unwrap();
    b.set_private_key(&rsa).unwrap();
    let ctx = b.build();
    let h = std::thread::spawn(move || {
        let (sock, _) = listener.accept().ok()?;
        sock.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
        let mut s = Ssl::new(&ctx).ok()?.accept(sock).ok()?;
        // Late, so that the client's buffers fill first.
        std::thread::sleep(Duration::from_millis(200));
        let mut got = vec![0u8; LEN];
        s.read_exact(&mut got).ok()?;
        s.write_all(b"done!").ok()?;
        Some(got)
    });
    let sock = TcpStream::connect(("127.0.0.1", port)).unwrap();
    small_buffer(&sock, libc::SO_SNDBUF);
    sock.set_nonblocking(true).unwrap();
    let mut s = Stream::client(&plain_ctx(Vec::new()), None, sock).unwrap();
    drive(|| s.connect()).unwrap();
    let data: Vec<u8> = (0..LEN).map(|i| u8::try_from(i % 251).unwrap()).collect();
    let mut blocked = 0;
    let n = loop {
        match s.write(&data) {
            Err(e) if e.code == Code::WantWrite => {
                blocked += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
            r => break r.unwrap(),
        }
    };
    assert_eq!(n, LEN);
    assert!(blocked > 0, "the socket never filled");
    let mut buf = [0u8; 5];
    let mut k = 0;
    while k < 5 {
        k += drive(|| s.read(&mut buf[k..])).unwrap();
    }
    assert_eq!(&buf, b"done!");
    assert_eq!(h.join().unwrap().unwrap(), data);
}

#[test]
fn no_protocol_left_fails_as_libssl() {
    let rsa = rsa_key();
    let cert = self_signed(&rsa, "rsa.test");
    let ctx = ClientCtx::new(ClientOptions {
        alpn: Vec::new(),
        verify: None,
        tls12: false,
        tls13: false,
        ..ClientOptions::default()
    })
    .unwrap();
    let (port, h) = server(&cert, &rsa, |_| {});
    let mut s = connect(port, &ctx, None);
    let e = drive(|| s.connect()).unwrap_err();
    assert_eq!(e.code, Code::Ssl);
    assert_eq!(
        e.lines(),
        vec!["error:0A0000BF:SSL routines::no protocols available".to_string()]
    );
    drop(s);
    assert!(h.join().unwrap().is_none());
    let sock = TcpStream::connect(("127.0.0.1", server(&cert, &rsa, |_| {}).0)).unwrap();
    let e = super::Blocking::connect(&ctx, None, sock).unwrap_err();
    assert_eq!(e.errors, vec![0x0A00_00BF]);
}

#[test]
fn a_stream_cafile_is_a_trust_store() {
    let rsa = rsa_key();
    let cert = self_signed(&rsa, "rsa.test");
    let mut pem = b"junk\n".to_vec();
    pem.extend_from_slice(&cert.to_pem().unwrap());
    let trust = Trust {
        cafile: Some(b"phar://x/ca.pem".to_vec()),
        capath: None,
    };
    // The file lookup cannot read the name; the stream's contents can.
    assert!(TrustStore::load(trust.clone()).is_none());
    assert!(TrustStore::from_pem(trust.clone(), b"no certificate\n").is_none());
    let store = TrustStore::from_pem(trust, &pem).unwrap();
    let ctx = ClientCtx::new(ClientOptions {
        alpn: Vec::new(),
        verify: Some((
            VerifySettings {
                allow_self_signed: false,
                depth: 9,
            },
            store,
        )),
        tls12: true,
        tls13: true,
        ..ClientOptions::default()
    })
    .unwrap();
    let (port, h) = server(&cert, &rsa, |_| {});
    let mut s = connect(port, &ctx, None);
    echo(&mut s).unwrap();
    assert_eq!(s.verify_result(), 0);
    assert!(h.join().unwrap().is_some());
    // Without a cafile, a capath that cannot be read leaves an empty store.
    let trust = Trust {
        cafile: None,
        capath: Some(Vec::new()),
    };
    assert!(TrustStore::load(trust).is_some());
}

/// A libssl server for `n` connections, each echoing 5 bytes: whether
/// each resumed a session.
fn resuming_server(
    cert: &X509,
    key: &PKey<Private>,
    max: SslVersion,
    n: usize,
) -> (u16, JoinHandle<Vec<bool>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut b = SslContextBuilder::new(SslMethod::tls_server()).unwrap();
    b.set_certificate(cert).unwrap();
    b.set_private_key(key).unwrap();
    b.set_max_proto_version(Some(max)).unwrap();
    b.set_session_id_context(b"rtls").unwrap();
    let ctx = b.build();
    let h = std::thread::spawn(move || {
        let mut reused = Vec::new();
        for _ in 0..n {
            let Ok((sock, _)) = listener.accept() else {
                break;
            };
            sock.set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let Ok(mut s) = Ssl::new(&ctx).unwrap().accept(sock) else {
                break;
            };
            reused.push(s.ssl().session_reused());
            let mut buf = [0u8; 5];
            if s.read_exact(&mut buf).is_err() || s.write_all(&buf).is_err() {
                break;
            }
            let _ = s.shutdown();
        }
        reused
    });
    (port, h)
}

#[test]
fn a_blocking_client_resumes_on_its_context() {
    let rsa = rsa_key();
    let cert = self_signed(&rsa, "rsa.test");
    for max in [SslVersion::TLS1_3, SslVersion::TLS1_2] {
        let (port, h) = resuming_server(&cert, &rsa, max, 2);
        let ctx = plain_ctx(Vec::new());
        for _ in 0..2 {
            let sock = TcpStream::connect(("127.0.0.1", port)).unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut s = super::Blocking::connect(&ctx, None, sock).unwrap();
            s.write_all(b"hello").unwrap();
            let mut buf = [0u8; 5];
            s.read_exact(&mut buf).unwrap();
            assert_eq!(&buf, b"hello");
            assert_eq!(s.pending(), 0);
            // The server's close_notify reads as the end of the data.
            assert_eq!(s.read(&mut buf).unwrap(), 0);
            s.shutdown().unwrap();
            assert!(s.peer_leaf().is_some());
        }
        assert_eq!(h.join().unwrap(), vec![false, true], "{max:?}");
    }
}

#[test]
fn a_server_that_demands_a_certificate_fails_the_connection() {
    use openssl::ssl::SslVerifyMode;
    let rsa = rsa_key();
    let cert = self_signed(&rsa, "rsa.test");
    let demand = |b: &mut SslContextBuilder| {
        b.set_verify_callback(
            SslVerifyMode::PEER | SslVerifyMode::FAIL_IF_NO_PEER_CERT,
            |_, _| true,
        );
    };
    // TLS 1.3: the client's handshake ends before the server's alert
    // (certificate_required), which the first read reports, as libssl's.
    let (port, h) = server(&cert, &rsa, demand);
    let mut s = connect(port, &plain_ctx(Vec::new()), None);
    drive(|| s.connect()).unwrap();
    let mut buf = [0u8; 4];
    let e = drive(|| s.read(&mut buf)).unwrap_err();
    assert_eq!(
        e.lines(),
        vec!["error:0A00045C:SSL routines::tlsv13 alert certificate required".to_string()]
    );
    assert!(h.join().unwrap().is_none());
    // TLS 1.2: the handshake fails on the server's alert.
    let (port, h) = server(&cert, &rsa, |b| {
        demand(b);
        b.set_max_proto_version(Some(SslVersion::TLS1_2)).unwrap();
    });
    let mut s = connect(port, &plain_ctx(Vec::new()), None);
    let e = drive(|| s.connect()).unwrap_err();
    assert_eq!(
        e.lines(),
        vec!["error:0A000410:SSL routines::sslv3 alert handshake failure".to_string()]
    );
    assert!(h.join().unwrap().is_none());
}

/// What a libssl client saw of a connection to our server.
#[derive(Debug)]
struct ClientSeen {
    cipher: String,
    version: String,
    alpn: Option<Vec<u8>>,
}

/// Our server for one connection, driven here, against a libssl client
/// on a thread (no verification) that echoes 5 bytes.
fn serve(
    ctx: &ServerCtx,
    setup: impl FnOnce(&mut openssl::ssl::SslConnectorBuilder) + Send + 'static,
) -> (Result<(), Error>, Option<ClientSeen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        let mut b = openssl::ssl::SslConnector::builder(SslMethod::tls_client()).unwrap();
        b.set_verify(openssl::ssl::SslVerifyMode::NONE);
        setup(&mut b);
        let sock = TcpStream::connect(("127.0.0.1", port)).ok()?;
        sock.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
        let mut cfg = b.build().configure().ok()?;
        cfg.set_verify_hostname(false);
        let mut s = cfg.connect("localhost", sock).ok()?;
        s.write_all(b"hello").ok()?;
        let mut buf = [0u8; 5];
        s.read_exact(&mut buf).ok()?;
        assert_eq!(&buf, b"hello");
        Some(ClientSeen {
            cipher: s.ssl().current_cipher()?.name().to_string(),
            version: s.ssl().version_str().to_string(),
            alpn: s.ssl().selected_alpn_protocol().map(<[u8]>::to_vec),
        })
    });
    let (sock, _) = listener.accept().unwrap();
    sock.set_nonblocking(true).unwrap();
    let mut s = Stream::server(ctx, sock).unwrap();
    let r = (|| {
        drive(|| s.connect())?;
        let mut got = Vec::new();
        while got.len() < 5 {
            let mut buf = [0u8; 16];
            let n = drive(|| s.read(&mut buf))?;
            got.extend_from_slice(&buf[..n]);
        }
        drive(|| s.write(&got))?;
        s.shutdown();
        Ok(())
    })();
    drop(s);
    (r, h.join().unwrap())
}

fn pkcs8(key: &PKey<Private>) -> Vec<u8> {
    key.private_key_to_pkcs8().unwrap()
}

fn server_ctx(key: &PKey<Private>, cert: &X509, alpn: Vec<Vec<u8>>) -> ServerCtx {
    ServerCtx::new(ServerOptions {
        alpn,
        tls12: true,
        tls13: true,
        cert: Some((vec![cert.to_der().unwrap()], pkcs8(key))),
        server_order: true,
        ..ServerOptions::default()
    })
    .unwrap()
}

#[test]
fn our_server_against_libssl() {
    let p384 = {
        let group = EcGroup::from_curve_name(Nid::SECP384R1).unwrap();
        PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap()
    };
    let ed = PKey::generate_ed25519().unwrap();
    let keys = [
        ("RSA", rsa_key(), "ECDHE-RSA-AES128-GCM-SHA256"),
        ("P-256", ec_key(), "ECDHE-ECDSA-AES128-GCM-SHA256"),
        ("P-384", p384, "ECDHE-ECDSA-AES128-GCM-SHA256"),
        ("Ed25519", ed, "ECDHE-ECDSA-AES128-GCM-SHA256"),
    ];
    for (name, key, tls12_suite) in keys {
        let cert = if name == "Ed25519" {
            let mut n = X509NameBuilder::new().unwrap();
            n.append_entry_by_text("CN", "ed.test").unwrap();
            let n = n.build();
            let mut b = X509::builder().unwrap();
            b.set_version(2).unwrap();
            b.set_subject_name(&n).unwrap();
            b.set_issuer_name(&n).unwrap();
            b.set_pubkey(&key).unwrap();
            b.set_not_before(&Asn1Time::days_from_now(0).unwrap())
                .unwrap();
            b.set_not_after(&Asn1Time::days_from_now(30).unwrap())
                .unwrap();
            b.sign(&key, MessageDigest::null()).unwrap();
            b.build()
        } else {
            self_signed(&key, "srv.test")
        };
        let ctx = server_ctx(&key, &cert, Vec::new());
        // TLS 1.3: the server's first suite, as a C server picks it.
        let (r, seen) = serve(&ctx, |_| {});
        r.unwrap_or_else(|e| panic!("{name}: {:?}", e.lines()));
        let seen = seen.unwrap();
        assert_eq!(seen.version, "TLSv1.3", "{name}");
        assert_eq!(seen.cipher, "TLS_AES_256_GCM_SHA384", "{name}");
        // TLS 1.2: PHP's default list's first suite for the key.
        let (r, seen) = serve(&ctx, |b| {
            b.set_max_proto_version(Some(SslVersion::TLS1_2)).unwrap();
        });
        r.unwrap_or_else(|e| panic!("{name} 1.2: {:?}", e.lines()));
        let seen = seen.unwrap();
        assert_eq!(seen.version, "TLSv1.2", "{name}");
        assert_eq!(seen.cipher, tls12_suite, "{name}");
    }
}

#[test]
fn our_server_alpn_and_failures() {
    let rsa = rsa_key();
    let cert = self_signed(&rsa, "srv.test");
    let ctx = server_ctx(&rsa, &cert, vec![b"http/1.1".to_vec(), b"h2".to_vec()]);
    let (r, seen) = serve(&ctx, |b| {
        b.set_alpn_protos(b"\x02h2\x08http/1.1").unwrap();
    });
    r.unwrap();
    assert_eq!(seen.unwrap().alpn.as_deref(), Some(&b"http/1.1"[..]));
    // No certificate: the handshake fails on both sides.
    let ctx = ServerCtx::new(ServerOptions {
        tls12: true,
        tls13: true,
        ..ServerOptions::default()
    })
    .unwrap();
    let (r, seen) = serve(&ctx, |_| {});
    assert_eq!(r.unwrap_err().code, Code::Ssl);
    assert!(seen.is_none());
    // A key rustls cannot sign with is none.
    let dsa = PKey::from_dsa(openssl::dsa::Dsa::generate(2048).unwrap()).unwrap();
    assert!(!super::signs_with(&pkcs8(&dsa)));
    assert!(super::signs_with(&pkcs8(&rsa)));
    // No protocol left.
    let ctx = ServerCtx::new(ServerOptions {
        cert: Some((vec![cert.to_der().unwrap()], pkcs8(&rsa))),
        ..ServerOptions::default()
    })
    .unwrap();
    let (r, seen) = serve(&ctx, |_| {});
    assert_eq!(
        r.unwrap_err().lines(),
        vec!["error:0A0000BF:SSL routines::no protocols available".to_string()]
    );
    assert!(seen.is_none());
}

#[test]
fn legacy_tls10_and_tls11_against_libssl() {
    let rsa = rsa_key();
    let cert = self_signed(&rsa, "legacy.test");
    for (ssl_ver, label, is_tls10) in [
        (SslVersion::TLS1, "TLSv1", true),
        (SslVersion::TLS1_1, "TLSv1.1", false),
    ] {
        // Our client against libssl server (multiple writes verify TLS 1.0 IV chaining).
        let (port, h) = server(&cert, &rsa, |b| {
            b.set_cipher_list("DEFAULT:@SECLEVEL=0").unwrap();
            b.set_min_proto_version(Some(ssl_ver)).unwrap();
            b.set_max_proto_version(Some(ssl_ver)).unwrap();
        });
        let cctx = ClientCtx::new(ClientOptions {
            tls10: is_tls10,
            tls11: !is_tls10,
            ..ClientOptions::default()
        })
        .unwrap();
        let mut s = connect(port, &cctx, Some("legacy.test"));
        echo(&mut s).unwrap_or_else(|e| panic!("{label} client: {:?}", e.lines()));
        assert_eq!(s.version_str(), label);
        let seen = h.join().unwrap().unwrap();
        assert_eq!(seen.version.as_deref(), Some(label));
        assert_eq!(seen.sni.as_deref(), Some("legacy.test"));

        // Our server against libssl client.
        let sctx = ServerCtx::new(ServerOptions {
            tls10: is_tls10,
            tls11: !is_tls10,
            cert: Some((vec![cert.to_der().unwrap()], pkcs8(&rsa))),
            ..ServerOptions::default()
        })
        .unwrap();
        let (r, seen) = serve(&sctx, move |b| {
            b.set_cipher_list("DEFAULT:@SECLEVEL=0").unwrap();
            b.set_min_proto_version(Some(ssl_ver)).unwrap();
            b.set_max_proto_version(Some(ssl_ver)).unwrap();
        });
        r.unwrap_or_else(|e| panic!("{label} server: {:?}", e.lines()));
        assert_eq!(seen.unwrap().version, label);
    }
}
