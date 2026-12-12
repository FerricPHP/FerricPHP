// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Binds the system libcurl lazily: `build/lazy_dl.rs` (shared from
//! php-libxml) generates stubs for the libcurl functions this crate calls,
//! which `dlopen` libcurl on first use, so its large dependency tree
//! (gnutls, libssh, libldap, kerberos, nghttp2, ...) costs nothing at
//! start-up. Falls back to an ordinary `-lcurl` link where the stubs are
//! unsupported or `PHPRUST_EAGER_LINK` is set.

#[path = "../php-libxml/build/lazy_dl.rs"]
mod lazy_dl;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../php-libxml/build/lazy_dl.rs");
    let lazy = lazy_dl::generate(&lazy_dl::LazyLib {
        tag: "curl",
        name: "curl",
        pkg: Some("libcurl"),
        suffix: None,
    });
    if !lazy {
        println!("cargo:rustc-link-lib=curl");
    }
    // php-src's `#if LIBCURL_VERSION_NUM >= ...` gates test the headers it
    // was compiled against (`curl/curlver.h`); this is their version.
    // Asking the loaded library at run time would load libcurl, and its
    // dependency tree, at every start-up.
    if let Some(num) = libcurl_version_num() {
        println!("cargo:rustc-env=PHP_LIBCURL_VERSION_NUM={num}");
    }
}

/// `pkg-config --modversion libcurl` ("8.5.0") as `LIBCURL_VERSION_NUM`
/// (`0x080500`), or `None` when pkg-config does not know libcurl.
fn libcurl_version_num() -> Option<u32> {
    let out = std::process::Command::new("pkg-config")
        .args(["--modversion", "libcurl"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let mut parts = text.trim().split('.').map(|part| {
        let digits = part
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(part.len());
        part[..digits].parse::<u32>().ok().filter(|&n| n <= 0xff)
    });
    let major = parts.next()??;
    let minor = parts.next().flatten().unwrap_or(0);
    let patch = parts.next().flatten().unwrap_or(0);
    Some(major << 16 | minor << 8 | patch)
}
