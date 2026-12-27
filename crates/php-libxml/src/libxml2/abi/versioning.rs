// Derived from libxml2 2.15.3 globals.c, through libxml-rs 0.1.0-alpha.60 src/abi/versioning.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors.
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! C ABI versioning — LIBXML2_VERSION, LIBXSLT_VERSION, runtime version APIs (§83, §84).
//!
//! This module implements the public C ABI version functions:
//! - `xmlLibxmlVersion()` — returns LIBXML2_VERSION as integer
//! - `xmlLibxmlVersionString()` — returns LIBXML2_VERSION string pointer
//! - `xmlParserVersion()` — alias for xmlLibxmlVersionString
//! - `xmlCheckVersion()` — runtime version compatibility check
//! - `xsltLibxsltVersion()` — returns LIBXSLT_VERSION as integer
//! - `xsltLibxsltVersionString()` — returns LIBXSLT_VERSION string pointer
//! - `xsltCheckVersion()` — runtime XSLT version compatibility check
//!
//! # Phase 1 status
//!
//! Complete — all version APIs are implemented.
//!
//! # Compatibility profile
//!
//! Currently targeting libxml2 2.15.3 / libxslt 1.1.45 compatibility
//! (the oracle toolchain on the reference system).
//!
//! # UPSTREAM-PARITY
//!
//! Upstream version format: major * 10000 + minor * 100 + micro
//! Example: 2.15.3 → 21503
//!
//! # Upstream contract
//!
//! Version reporting per upstream `globals.c` (`xmlLibxmlVersion`,
//! `xmlParserVersion`, `xmlCheckVersion`) and `parser.c`; the libxslt version
//! surface per `xslt.c`/`xslt.h`. The parity target is libxml2 2.15.3 /
//! libxslt 1.1.45 — the system oracle DSOs.
//!
//! # Conceptual behavior
//!
//! This module implements the runtime version-reporting functions: numeric
//! (major*10000 + minor*100 + micro) and string forms, plus
//! `xmlCheckVersion`/`xsltCheckVersion` gatekeeping. The versioned symbols
//! exported as DATA live in `data_globals.rs`; this module supplies the
//! pure-Rust computation and the internal (non-exported) string helpers.
//!
//! # Ownership & safety invariants
//!
//! Returned version strings are static NUL-terminated byte slices — the caller
//! must never free them (borrowed/static contract). The numeric constants are
//! compile-time; nothing here allocates or transfers ownership.
//!
//! # Historical quirks & epochs
//!
//! R-000167 (11.1-S): `xsltLibxsltVersion` was exported as a function (symbol
//! type T) while upstream 1.1.45 declares it `XSLTPUBVAR const int` (symbol
//! type R) — a consumer reading the value per the header contract got code
//! bytes; all four version symbols now match the oracle nm -D types. R-000133:
//! `xmlCheckVersion` was declared-but-unexported and had to be implemented.
//! QUIRK-0003/LORE-0004 record that the NEWS file lagged releases in the
//! 2.7-2.9 era, so version identity must come from git tags, not NEWS.
//!
//! # Deliberate oddities
//!
//! `xmlParserVersion` is the git-version string `21503-GITv2.15.3` (the
//! oracles own `--version` output, per SEMANTIC_EPOCHS section 1) rather than
//! a plain `2.15.3` — deliberate parity with the oracle DSO. The
//! candidate-only `xsltLibxsltVersionString` helper exists internally but is
//! deliberately not exported (upstream has no such symbol).
//!
//! # Proving courts
//!
//! The DSO-LOADER court verifies symbol-type parity (R vs T vs D) against the
//! oracle for the version data symbols (R-000167); ABI-DATA, GLOBAL-STATE and
//! PARSER families cover the version entry points; the ORACLE-IDENTITY court
//! family fingerprints the candidate binary against the oracle version output.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to export the version values as plain
//! functions again — R-000167 showed the header declares them as data, so any
//! C consumer reading `xsltLibxsltVersion` per the header contract would read
//! code bytes instead of the int. The symbol type must match the oracle DSO
//! exactly; the version string must stay the git-version form or the
//! version-dependent courts would fail.

#![allow(non_upper_case_globals)]

use core::ffi::c_char;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::Ordering;
use std::os::raw::c_int;

// ═══════════════════════════════════════════════════════════════════════════════
// Target Version Constants
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// Version Macros (also defined in types.rs for compile-time use)
// ═══════════════════════════════════════════════════════════════════════════════




// ═══════════════════════════════════════════════════════════════════════════════
// Initialization Tracking
// ═══════════════════════════════════════════════════════════════════════════════

/// Whether the library has been initialized.
static INITIALIZED: AtomicBool = AtomicBool::new(false);

/// Mark the library as initialized.
pub fn set_initialized() {
    INITIALIZED.store(true, Ordering::Release);
}


// ═══════════════════════════════════════════════════════════════════════════════
// libxml2 Version Functions
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// libxslt Version Functions
// ═══════════════════════════════════════════════════════════════════════════════



/// Convert a C string pointer to a byte slice (NULL-safe).
///
/// # SAFETY
///
/// - `ptr` must be a valid null-terminated C string or NULL.
pub unsafe fn c_str_to_bytes<'a>(ptr: *const c_char) -> Option<&'a [u8]> {
    if ptr.is_null() {
        return None;
    }
    let len = unsafe { libc::strlen(ptr) };
    Some(unsafe { core::slice::from_raw_parts(ptr as *const u8, len) })
}


// ═══════════════════════════════════════════════════════════════════════════════
// Feature Detection
// ═══════════════════════════════════════════════════════════════════════════════

// ═══════════════════════════════════════════════════════════════════════════════
// Compile-time Version Macros (for Rust consumers)
// ═══════════════════════════════════════════════════════════════════════════════













// ═══════════════════════════════════════════════════════════════════════════════
// Tests
