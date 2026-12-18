// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Locates the system libxml2 through `pkg-config` (package `libxml-2.0`)
//! and emits the link directives. Falls back to a plain `-lxml2` when
//! `pkg-config` is unavailable.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    println!("cargo:rerun-if-env-changed=LIBXML2_LIB_DIR");
    println!("cargo:rerun-if-env-changed=LIBXML2_VERSION");

    check_minimum_version();

    if let Ok(dir) = std::env::var("LIBXML2_LIB_DIR") {
        println!("cargo:rerun-if-changed={dir}/libxml2.a");
        println!("cargo:rustc-link-search=native={dir}");
        println!("cargo:rustc-link-lib=xml2");
        return;
    }

    let output = Command::new("pkg-config")
        .args(["--libs", "libxml-2.0"])
        .output();
    let mut linked = false;
    if let Ok(out) = output {
        if out.status.success() {
            let flags = String::from_utf8_lossy(&out.stdout);
            for flag in flags.split_whitespace() {
                if let Some(dir) = flag.strip_prefix("-L") {
                    println!("cargo:rustc-link-search=native={dir}");
                } else if let Some(lib) = flag.strip_prefix("-l") {
                    println!("cargo:rustc-link-lib={lib}");
                    linked = true;
                }
            }
        }
    }
    if !linked {
        println!("cargo:rustc-link-lib=xml2");
    }
}

/// php-src's minimum (`build/php.m4`: `libxml-2.0 >= 2.9.4`).
const MINIMUM: &str = "2.9.4";

/// Fails the build, with a message that says why, on a libxml2 older than
/// php-src supports (when `pkg-config` knows the installed version; without
/// it the link is the only check). Version-dependent choices are left to
/// libxml2's own headers, read by the crates' C glue (`valuePop` in
/// php-dom and php-xsl), as php-src leaves them: nothing here hard-codes the
/// release that renamed a function.
fn check_minimum_version() {
    if let Ok(v) = std::env::var("LIBXML2_VERSION") {
        println!("cargo:rustc-env=PHP_LIBXML_DOTTED_VERSION={v}");
        return;
    }
    let Ok(out) = Command::new("pkg-config")
        .args(["--modversion", "libxml-2.0"])
        .output()
    else {
        return;
    };
    if !out.status.success() {
        return;
    }
    let found = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    // `LIBXML_VERSION`/`LIBXML_DOTTED_VERSION` are the version of the
    // headers php-src was compiled against (`xmlversion.h`).
    println!("cargo:rustc-env=PHP_LIBXML_DOTTED_VERSION={found}");
    let ok = Command::new("pkg-config")
        .args(["--atleast-version", MINIMUM, "libxml-2.0"])
        .status()
        .is_ok_and(|s| s.success());
    assert!(
        ok,
        "libxml2 {found} is older than {MINIMUM}, the oldest php-src supports; \
         install libxml2 {MINIMUM} or later (or point PKG_CONFIG_PATH at one)"
    );
}
