// Derived from libxslt 1.1.45 xsltutils.c and xslt.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_xslt.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! C ABI exports for libxslt.so.1 — no_mangle extern "C" functions (§1, §16).
//!
//! This module contains all `#[no_mangle] pub extern "C"` function definitions
//! that form the public ABI of libxslt.so.1.
//!
//! # Phase 8 status
//!
//! Complete — all major XSLT ABI entry points are defined and wired to the
//! native-Rust XSLT engine (`src/xslt`).
//!
//! # Organization
//!
//! The bulk of the XSLT implementation lives in `src/xslt/*` modules which
//! declare their own `#[no_mangle]` exports. This module holds the
//! remaining top-level ABI functions: version, init/cleanup, features,
//! error handler wiring, and engine version reporting.

#![allow(non_snake_case)]
#![allow(unused_variables)]

// SAFETY-SCOPE: EXPORT-XSLT-MECHANICAL-001
// (11.1-Z.3 proof scope, classified-generated) — this module is the
// mechanical extern-"C" export surface: every `unsafe` block in it is
// the documented indirection/registry-access pattern whose validity
// rests on the upstream C contract, and the exported signatures are
// machine-measured by the ABI-FUNCTION-SIGNATURE and DSO-LOADER
// courts and the C-API differential probes. The safety contract of
// each export is stated in its own doc comment; this scope covers the
// mechanical wrappers' unsafe blocks.

use core::ffi::c_void;
use std::os::raw::c_char;

use crate::libxml2::abi::structs::*;

// ═══════════════════════════════════════════════════════════════════════════════
// 1. Version & Initialization
// ═══════════════════════════════════════════════════════════════════════════════
//
// The version surfaces are exported as DATA from `crate::libxml2::abi::data_globals`
// (upstream XSLTPUBVAR const symbols, oracle DSO types R/D):
//   - xsltLibxmlVersion  (const int 21501, R)
//   - xsltLibxsltVersion (const int 10145, R)   — was a function (T), R-000167
//   - xsltEngineVersion  (const char *, D)      — was a function (T), R-000167
// `xsltLibxsltVersionString` / `xsltCheckVersion` are NOT exported by the
// oracle DSO and not declared by upstream xslt.h; the candidate keeps Rust
// equivalents in crate::libxml2::abi::versioning for internal use only (the
// previous #[no_mangle] function exports were candidate-only extras).
//
// # Upstream contract
//
// The parity target is the libxslt.so.1 export surface of the oracle DSO
// (libxslt 1.1.45): `xslt.c`, `xsltutils.c` and `transform.c` entry points
// with the `xslt.h`/`transform.h` signatures. Residuals R-000135, R-000136,
// R-000160, R-000161, R-000165, R-000166, R-000167 and R-000168 touch this
// module.
//
// # Conceptual behavior
//
// This module implements the top-level libxslt ABI: version reporting,
// init/cleanup, feature queries, error-handler wiring and the engine version
// data symbols. The bulk of the XSLT engine lives in `src/xslt/*` with its
// own `#[no_mangle]` exports; this module holds the rest.
//
// # Ownership & safety invariants
//
// The version surfaces are exported as DATA (`xsltLibxsltVersion` const int,
// R; `xsltEngineVersion` const char, D) matching the oracle nm -D types — a
// consumer reading them per the header contract gets the value, not code
// bytes (R-000167). Error-handler contexts are caller-kept user-data
// (OWNERSHIP_ATLAS section 6); global state is lazy-initialized like
// upstream.
//
// # Historical quirks & epochs
//
// E-008 (SEMANTIC_EPOCHS): the libxslt core transform output is byte-identical
// from 1.1.26 (2009) through 1.1.45 — a fully stable epoch. R-000167
// (11.1-S): `xsltLibxsltVersion` was a function (T) and became a data symbol
// (R); `xsltLibxsltVersionString` is a candidate-only extra and is
// deliberately not exported. R-000160: `xsltGetDebuggerStatus`/
// `xsltExtensionInstructionResultRegister` have trivial upstream bodies
// (return 0) dispositioned as intentional no-ops.
//
// # Deliberate oddities
//
// The missing `xsltLibxsltVersionString`/`xsltCheckVersion` exports (upstream
// has no such symbols — the previous function exports were candidate-only
// extras, removed for ABI honesty) and the R-000160 trivial-body no-ops are
// the deliberate oddities here.
//
// # Proving courts
//
// The BUILD-CONFIG-SCRIPT, CLI-XSLTPROC, EXSLT, ORACLE-IDENTITY,
// PREPROCESSOR-SURFACE and XSLT court families plus DSO-LOADER (symbol-type
// parity vs the oracle) and HEADER-COMPILE cover this module.
//
// # Tempting simplifications that would break parity
//
// A tempting simplification is to re-export `xsltLibxsltVersion` as a function
// for convenience — R-000167 proved the symbol type must match the oracle (R
// vs T) or C consumers reading the const int read code bytes. Another
// shortcut, adding convenience exports upstream does not have, pollutes the
// drop-in surface and would break the DSO-LOADER symbol-type parity check.

/// Initialize the XSLT library.
///
/// Registers the default error handlers and initializes global state.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xsltInit(void);
/// ```
pub fn xsltInit() {
    crate::libxml2::abi::versioning::set_initialized();
    // xslt.c xsltInit: the built-in extras (libxslt:debug, saxon:output,
    // xalan:write, xt:document, xsl:document) are registered once, until
    // xsltUninit.
    if !XSLT_INITIALIZED.swap(true, core::sync::atomic::Ordering::Relaxed) {
        unsafe {
            crate::libxml2::abi::exports_xslt_ext::xsltRegisterAllExtras();
        }
    }
}

/// xslt.c's `initialized`: whether xsltInit has registered the extras.
pub(crate) static XSLT_INITIALIZED: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);


// ═══════════════════════════════════════════════════════════════════════════════
// 2. Stylesheet Compilation
// ═══════════════════════════════════════════════════════════════════════════════
//
// The stylesheet lifecycle functions are declared with #[no_mangle] in
// `src/xslt/stylesheet/mod.rs` (xsltStylesheetCreate, xsltParseStylesheetDoc,
// xsltParseStylesheetFile, xsltParseStylesheetMemory, xsltFreeStylesheet,
// xsltGetStylesheetDoc, xsltSetStylesheetDoc).

// ═══════════════════════════════════════════════════════════════════════════════
// 3. Transformation
// ═══════════════════════════════════════════════════════════════════════════════
//
// The transform functions are declared with #[no_mangle] in
// `src/xslt/transform/mod.rs` (xsltApplyStylesheet, xsltApplyStylesheetStacked,
// xsltApplyStylesheetUser, xsltFreeTransformResult, xsltNewTransformContext,
// xsltFreeTransformContext).

// ═══════════════════════════════════════════════════════════════════════════════
// 4. Security
// ═══════════════════════════════════════════════════════════════════════════════
//
// The security functions are declared with #[no_mangle] in
// `src/xslt/security/mod.rs` (xsltNewSecurityPrefs, xsltFreeSecurityPrefs,
// xsltSetSecurityPrefs, xsltGetSecurityPrefs, xsltSetDefaultSecurityPrefs,
// xsltGetDefaultSecurityPrefs).

// ═══════════════════════════════════════════════════════════════════════════════
// 5. Extensions
// ═══════════════════════════════════════════════════════════════════════════════
//
// The extension registration functions are declared with #[no_mangle] in
// `src/xslt/extensions/mod.rs` (xsltRegisterExtFunction, xsltRegisterExtElement).

// Initialize the EXSLT module.
//
// # UPSTREAM-PARITY
//
// ```c
// void exsltRegisterAll(void);
// ```
//
// Declared with #[no_mangle] in `src/exslt/mod.rs`.
// ═══════════════════════════════════════════════════════════════════════════════
// 6. Save Result to File
// ═══════════════════════════════════════════════════════════════════════════════
//
// The save functions are declared with #[no_mangle] in
// `src/xslt/serialization/mod.rs` (xsltSaveResultToFile, xsltSaveResultToFd,
// xsltSaveResultToString).

// ═══════════════════════════════════════════════════════════════════════════════
// 7. Debug/Utility
// ═══════════════════════════════════════════════════════════════════════════════



// ═══════════════════════════════════════════════════════════════════════════════
// Debugger / locale / UTF-8 helpers (11.1-X R-000165 closure)
// ═══════════════════════════════════════════════════════════════════════════════
//
// Ported from archaeology/libxslt-git (xsltutils.c / xsltInternals.h).
// These entry points are declared by the drop-in headers and were missing
// from the candidate DSO (header-compile allowlist).






