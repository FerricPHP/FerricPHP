// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A TLS client on rustls ([`php_openssl::rtls`]) against a local libssl
//! server, and the peer-name match PHP applies after the handshake.

use super::common;
use common::*;
use php_openssl::rtls::{ClientCtx, ClientOptions, Stream, Trust, TrustStore, VerifySettings};
use php_openssl::tls::peer_name_matches;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

fn server() -> u16 {
    use openssl::ssl::{SslAcceptor, SslFiletype, SslMethod};
    let mut b = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls()).unwrap();
    b.set_security_level(0);
    b.set_certificate_chain_file(fixture("cert.crt")).unwrap();
    b.set_private_key_file(fixture("private_rsa_1024.key"), SslFiletype::PEM)
        .unwrap();
    b.set_alpn_select_callback(|_, client| {
        openssl::ssl::select_next_proto(b"\x08http/1.1", client)
            .ok_or(openssl::ssl::AlpnError::NOACK)
    });
    let acceptor = b.build();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            if let Ok(mut tls) = acceptor.accept(s) {
                let mut buf = [0u8; 4];
                if tls.read_exact(&mut buf).is_ok() {
                    let _ = tls.write_all(b"pong");
                }
            }
        }
    });
    port
}

/// A client context offering h2 and http/1.1, verifying the peer against
/// the default CA locations when `verify` is set.
fn ctx(verify: bool) -> ClientCtx {
    let verify = verify.then(|| {
        let store = TrustStore::load(Trust {
            cafile: None,
            capath: None,
        })
        .unwrap();
        (
            VerifySettings {
                allow_self_signed: false,
                depth: 9,
            },
            store,
        )
    });
    ClientCtx::new(ClientOptions {
        alpn: vec![b"h2".to_vec(), b"http/1.1".to_vec()],
        verify,
        tls12: true,
        tls13: true,
        ..ClientOptions::default()
    })
    .unwrap()
}

#[test]
fn tls_client_policies() {
    let port = server();
    let tcp = || TcpStream::connect(("127.0.0.1", port)).unwrap();

    // No verification: works, ALPN negotiated, the peer's certificate read.
    let mut c = Stream::client(&ctx(false), Some("localhost"), tcp()).unwrap();
    c.connect().unwrap();
    assert_eq!(c.alpn(), Some(&b"http/1.1"[..]));
    assert_eq!(c.write(b"ping").unwrap(), 4);
    let mut buf = [0u8; 4];
    let mut got = 0;
    while got < buf.len() {
        let n = c.read(&mut buf[got..]).unwrap();
        assert!(n > 0, "the server closed early");
        got += n;
    }
    assert_eq!(&buf, b"pong");
    let chain = c.peer_chain();
    let leaf = openssl::x509::X509::from_der(&chain[0]).unwrap();
    let fp = leaf.digest(openssl::hash::MessageDigest::sha1()).unwrap();
    let hex: String = fp.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, "6e6fd1ea10a5a23071d61c728ee9b40df6dbc33c");

    // Default verification with a self-signed, expired cert fails.
    let mut c = Stream::client(&ctx(true), Some("localhost"), tcp()).unwrap();
    let err = c.connect().unwrap_err();
    assert!(
        err.lines()[0].starts_with("error:0A000086:SSL routines::"),
        "{:?}",
        err.lines()
    );

    // Name verification against the CN, as PHP applies it after the
    // handshake (`verify_peer_name`, `peer_name`).
    assert!(!peer_name_matches(&chain[0], "localhost"));
    assert!(peer_name_matches(&chain[0], "Henrique do N. Angelo"));
}
