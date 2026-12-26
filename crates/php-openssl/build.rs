// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Links the system libcrypto, and binds libssl lazily (`build/lazy_dl.rs`,
//! shared from php-libxml: stubs that `dlopen` it on first use) unless the
//! `libssl-tls` feature is on: TLS runs on rustls, and libssl serves only
//! the fallbacks of `src/ffi/ssl.rs`, so a PHP process should not load it
//! at start-up. With `libssl-tls` on, `openssl-sys` links both libraries.

#[path = "../php-libxml/build/lazy_dl.rs"]
mod lazy_dl;

use std::process::Command;

/// `pkg-config --variable=libdir <pkg>`, when pkg-config knows it.
fn libdir(pkg: &str) -> Option<String> {
    let out = Command::new("pkg-config")
        .args(["--variable=libdir", pkg])
        .output()
        .ok()?;
    let d = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && !d.is_empty()).then_some(d)
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../php-libxml/build/lazy_dl.rs");
    if std::env::var_os("CARGO_FEATURE_LIBSSL_TLS").is_some() {
        return;
    }
    if let Some(d) = libdir("libcrypto") {
        println!("cargo:rustc-link-search=native={d}");
    }
    println!("cargo:rustc-link-lib=crypto");
    let lazy = lazy_dl::generate(&lazy_dl::LazyLib {
        tag: "ssl",
        name: "ssl",
        pkg: Some("libssl"),
        suffix: None,
    });
    if !lazy {
        println!("cargo:rustc-link-lib=ssl");
    }
}
