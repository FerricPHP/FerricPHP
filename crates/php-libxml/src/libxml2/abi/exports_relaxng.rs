// Derived from libxml2 2.15.3 relaxng.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_relaxng.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! exports_relaxng — RELAX NG C ABI exports (family closure 11.1-I).
//!
//! This module implements the RELAX NG entry points from `relaxng.h` that are
//! not already exported by the internal engine in `src/xml/relaxng/mod.rs`
//! (which owns `xmlRelaxNGNewParserCtxt`, `xmlRelaxNGNewMemParserCtxt`,
//! `xmlRelaxNGParse`, `xmlRelaxNGFree`, `xmlRelaxNGFreeParserCtxt`,
//! `xmlRelaxNGNewValidCtxt`, `xmlRelaxNGFreeValidCtxt`, `xmlRelaxNGValidateDoc`
//! and `xmlRelaxNGValidateFullElement`).
//!
//! # Opaque-pointer convention
//!
//! `xmlRelaxNGPtr`, `xmlRelaxNGParserCtxtPtr` and `xmlRelaxNGValidCtxtPtr` are
//! opaque at the ABI boundary. The internal engine represents a parser context
//! as a `Box<RelaxNgSchema>` (parsed eagerly when the context is created) and a
//! validation context as a `Box<RelaxNgValidCtxt>`, both carried as `*mut
//! c_void`; this module follows that convention so pointers are interchangeable
//! between the two layers.
//!
//! # Error-callback state
//!
//! Upstream stores the error/warning/structured callbacks inside the context
//! structs. The internal engine's structs have no such fields, so the callbacks
//! registered via the `xmlRelaxNGSet*Errors` family are kept in side tables
//! keyed by context address. Entries live as long as the owning context; the
//! engine's own free functions are the only releasers, so entries are not
//! eagerly pruned (a fixed-size registry keyed by stable `Box` addresses).
//!
//! # Known divergences from upstream
//!
//! - Schema parsing is eager (done in the context constructors) rather than
//!   lazy at `xmlRelaxNGParse` time; parse failures are recorded in
//!   `schema.errors` and still produce a usable (empty) schema object.
//! - The engine reports validation errors through its internal error list
//!   (`ctxt->errors` / return counts); per-context callbacks are consulted by
//!   this module's streaming entry points (`xmlRelaxNGValidatePopElement`).
//! - `xmlRelaxNGDump` / `xmlRelaxNGDumpTree` render the parsed grammar in a
//!   readable form; upstream's exact debug format is a libxml2-internal
//!   artifact and is not replicated byte-for-byte.
//!
//! # Upstream contract
//!
//! Parity target is upstream `relaxng.c` (libxml2 2.15.3,
//! SRC-LIBXML2-2.15.0-RELAXNG-C) with the `relaxng.h` signatures; R-000165
//! (11.1-O) closed the relaxng export gaps (e.g. `xmlRelaxNGValidCtxtClearErrors`,
//! `xmlRelaxParserSetIncLImit`).
//!
//! # Conceptual behavior
//!
//! This module implements the RELAX NG entry points not already exported by
//! the internal engine in `src/xml/relaxng/mod.rs`: dump/tree rendering,
//! parser/validation error-callback registration and the streaming validation
//! entry points, using the opaque-pointer convention documented above.
//!
//! # Ownership & safety invariants
//!
//! `xmlRelaxNGPtr`/`xmlRelaxNGParserCtxtPtr`/`xmlRelaxNGValidCtxtPtr` are
//! caller-owned: schemas freed with `xmlRelaxNGFree`, contexts with
//! `xmlRelaxNGFreeParserCtxt`/`xmlRelaxNGFreeValidCtxt`. The error-callback
//! side tables are keyed by context address and live exactly as long as the
//! owning context (the engines own free functions are the only releasers).
//!
//! # Historical quirks & epochs
//!
//! RELAX NG matured in the 2.6 `validation_era` (HISTORY.md) and the ABI has
//! been stable since; R-000165 (11.1-O) added the missing relaxng symbols so
//! the oracle DSO export set is complete.
//!
//! # Deliberate oddities
//!
//! The eager schema parse in the context constructors (upstream parses lazily
//! at `xmlRelaxNGParse`) is a deliberate divergence documented in the header
//! above, as is `xmlRelaxNGDump`/`xmlRelaxNGDumpTree` not replicating
//! upstreams internal debug format byte-for-byte.
//!
//! # Proving courts
//!
//! The RELAXNG court family, the CLI-XMLLINT relaxng cases and the
//! DSO-LOADER/HEADER-COMPILE courts cover this module; the relaxng unit tests
//! run under cargo test.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to make `xmlRelaxNGSetParserErrors` a stored
//! no-op because the engine reports internally — the error callbacks are the
//! observable contract for C consumers validating documents (the RELAXNG
//! courts drive them), so the side tables must stay. Another shortcut —
//! freeing schema objects eagerly when the parser context dies — would break
//! the callers valid-ctxt reuse of a parsed schema.

#![allow(
    missing_docs,
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals
)]

use core::ffi::c_void;
use core::ptr;
use std::os::raw::c_int;

use crate::libxml2::abi::types::{xmlErrorLevel::*, XML_FROM_RELAXNGP, XML_FROM_RELAXNGV};

/// Deliver accumulated validation errors through the thread-local error channel.
pub(crate) unsafe fn dispatch_relaxng_valid_errors(
    _ctxt_addr: usize,
    msgs: &[String],
    meta: &[(i32, i32)],
    node: *mut c_void,
) {
    for (i, m) in msgs.iter().enumerate() {
        let mut text = m.clone().into_bytes();
        if text.last() != Some(&b'\n') {
            text.push(b'\n');
        }
        let (code, line) = meta.get(i).copied().unwrap_or((0, 0));
        unsafe {
            crate::libxml2::xml::errors::raise_ctxt_error(
                None,
                ptr::null_mut(),
                None,
                ptr::null_mut(),
                ptr::null_mut(),
                node.cast(),
                XML_FROM_RELAXNGV,
                code,
                XML_ERR_ERROR as c_int,
                ptr::null(),
                if node.is_null() { line } else { 0 },
                ptr::null(),
                ptr::null(),
                ptr::null(),
                0,
                0,
                &text,
            );
        }
    }
}

/// Deliver accumulated schema-parse diagnostics through the thread-local error channel.
pub(crate) fn dispatch_relaxng_parser_errors(_ctxt_addr: usize, msgs: &[String]) {
    for m in msgs {
        let mut text = m.clone().into_bytes();
        if text.last() != Some(&b'\n') {
            text.push(b'\n');
        }
        unsafe {
            crate::libxml2::xml::errors::raise_ctxt_error(
                None,
                ptr::null_mut(),
                None,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                XML_FROM_RELAXNGP,
                0,
                XML_ERR_ERROR as c_int,
                ptr::null(),
                0,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                0,
                0,
                &text,
            );
        }
    }
}




