// Derived from libxml2 2.15.3 xmlschemas.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_schema.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! exports_schema — C ABI exports for the XML Schema family.
//!
//! Implements the public ABI of the upstream headers `xmlschemas.h`,
//! `xmlschemastypes.h` and `schematron.h` (family closure 11.1-I).
//!
//! The internal XSD engine lives in `src/xml/schemas` (`XsdSchema`,
//! `xsd_parse`, `xsd_validate`, `xsd_validate_datatype`). It powers
//! `xmllint --schema` and is oracle-verified, so every function here that
//! needs real schema behavior is wrapped around that engine. Datatype-value
//! machinery (`xmlSchemaVal`, `xmlSchemaFacet`, built-in `xmlSchemaType`
//! descriptors) does not exist in the internal engine and is provided here
//! as small `repr(C)` structs allocated through the crate allocator.
//!
//! # UPSTREAM-PARITY
//!
//! All 57 functions below follow the exact oracle signatures. Behavior notes:
//!
//! - Parser/validation context *state* (error callbacks, options, filename,
//!   locator) is stored in side registries keyed by context address, because
//!   the internal engine's `xmlSchemaNewParserCtxt`/`xmlSchemaNewValidCtxt`
//!   (defined in `src/xml/schemas/mod.rs`) box the schema/validation structs
//!   directly and cannot be extended without breaking that module's layout.
//! - `xmlSchemaNewDocParserCtxt` boxes a parsed `XsdSchema`, matching the
//!   internal engine convention that `xmlSchemaParse` returns its context
//!   as the schema pointer (`schema == pctxt`).
//! - Functions requiring streaming/SAX interception the internal DOM engine
//!   cannot provide (`xmlSchemaSAXPlug`, `xmlSchemaValidateStream` without a
//!   readable input buffer) are simplified and documented inline.
//!
//! # Upstream contract
//!
//! Parity target is upstream `xmlschemas.c`, `xmlschemastypes.c` and
//! `schematron.c` (libxml2 2.15.3) with the `xmlschemas.h`/
//! `xmlschemastypes.h`/`schematron.h` signatures; R-000165 closed the xsd
//! export gaps and R-000168 (11.1-U) recorded the platform-conditional
//! surface (c_ulong-vs-u64 width bugs in `xmlSchemaValidateFacetWhtsp` were
//! fixed by that residual).
//!
//! # Conceptual behavior
//!
//! This module implements the XML Schema ABI: schema parse/validate contexts,
//! datatype value/facet machinery (`xmlSchemaVal`, `xmlSchemaFacet`, built-in
//! `xmlSchemaType` descriptors), the white-space normalization helpers and the
//! SAX-plug streaming entry points. Real schema behavior wraps the internal
//! `src/xml/schemas` engine (which powers `xmllint --schema`); the datatype
//! descriptors are provided here as small `repr(C)` structs.
//!
//! # Ownership & safety invariants
//!
//! Schema/validation contexts are caller-owned (freed with `xmlSchemaFree`/
//! `xmlSchemaFreeParserCtxt`/`xmlSchemaFreeValidCtxt`); datatype values and
//! facet objects are xml-allocator objects freed with `xmlSchemaFreeValue`/
//! `xmlSchemaFreeFacet`; the side registries for context state live as long
//! as the owning context. R-000168 fixed word-size-dependent typing so the
//! mirror is correct on 32-bit/arm64.
//!
//! # Historical quirks & epochs
//!
//! XML Schema support was added in the 2.6 `validation_era` (HISTORY.md) and
//! the schema ABI has been stable since; R-000165 (11.1-O) added the missing
//! schema symbols (e.g. `xmlSchemaSetResourceLoader`) and R-000168 (11.1-U)
//! audited the platform-conditioned families.
//!
//! # Deliberate oddities
//!
//! The streaming/SAX entry points that the internal DOM engine cannot provide
//! (`xmlSchemaSAXPlug`, `xmlSchemaValidateStream`) are simplified with the
//! divergence documented inline per function — deliberate, not silent.
//!
//! # Proving courts
//!
//! The CLI-XMLLINT XSD cases, the data-ABI schema probes and the
//! DSO-LOADER/HEADER-COMPILE courts cover this module; the schemas unit tests
//! run under cargo test.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to type the datatype machinery with platform
//! `c_ulong` everywhere — R-000168 proved that produces word-size-dependent
//! bugs (the facet-whitespace probe caught the width error); the mirror must
//! stay fixed-width. Another shortcut, dropping the built-in type descriptors,
//! would break `xmlSchemaGetBuiltInType` consumers that enumerate the
//! predefined datatypes.

#![allow(
    missing_docs,
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals
)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]
#![allow(missing_debug_implementations)]

// SAFETY-SCOPE: EXPORT-SCHEMA-MECHANICAL-001
// (11.1-Z.3 proof scope, classified-generated) — this module is the
// mechanical extern-"C" export surface: every `unsafe` block in it is
// the documented indirection/registry-access pattern whose validity
// rests on the upstream C contract, and the exported signatures are
// machine-measured by the ABI-FUNCTION-SIGNATURE and DSO-LOADER
// courts and the C-API differential probes. The safety contract of
// each export is stated in its own doc comment; this scope covers the
// mechanical wrappers' unsafe blocks.

use core::ffi::c_void;
use core::ptr;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::os::raw::{c_char, c_int, c_uint, c_ulong};

use crate::libxml2::abi::callbacks::{
    xmlStructuredErrorFunc, xmlValidityErrorFunc, xmlValidityWarningFunc,
};
use crate::libxml2::abi::structs::{
    _xmlParserCtxt, _xmlSAXHandler,
};
use crate::libxml2::abi::types::{
    xmlChar, xmlErrorLevel, XML_FROM_SCHEMASP, XML_FROM_SCHEMASV,
};

// ═══════════════════════════════════════════════════════════════════════════════
// Opaque upstream types
// ═══════════════════════════════════════════════════════════════════════════════

// These mirror the forward-declared opaque structs in the upstream headers
// (`typedef struct _xmlSchema xmlSchema;` etc.). They are only ever used
// through pointers, so uninhabited enums are ABI-identical to the opaque
// C structs.

pub enum xmlSchemaValidCtxt {}


// ═══════════════════════════════════════════════════════════════════════════════
// Internal representations (allocated with Box / the crate allocator)
// ═══════════════════════════════════════════════════════════════════════════════

/// State kept for a parser context (side registry).
#[derive(Default, Clone, Copy)]
struct ParserState {
    err: Option<xmlValidityErrorFunc>,
    ctx: usize,
    serror: Option<xmlStructuredErrorFunc>,
    sctx: usize,
}

/// State kept for a validation context (side registry).
#[derive(Default, Clone, Copy)]
struct ValidState {
    err: Option<xmlValidityErrorFunc>,
    ctx: usize,
    serror: Option<xmlStructuredErrorFunc>,
    sctx: usize,
    options: c_int,
    filename: usize, // raw const char* (upstream stores the pointer, not a copy)
}

static PARSER_STATES: Lazy<Mutex<HashMap<usize, ParserState>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static VALID_STATES: Lazy<Mutex<HashMap<usize, ValidState>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Read the validation options (xmlSchemaSetValidOptions) registered for a
/// validation context in the side registry. The schema engine consults them
/// when deciding whether to create default/fixed attributes on the instance
/// (XML_SCHEMA_VAL_VC_I_CREATE).
pub(crate) fn valid_ctxt_options(ctxt_addr: usize) -> c_int {
    let guard = VALID_STATES.lock();
    guard.get(&ctxt_addr).map(|s| s.options).unwrap_or(0)
}

// ═══════════════════════════════════════════════════════════════════════════════
// Constants (upstream values)
// ═══════════════════════════════════════════════════════════════════════════════




// xmlSchemaValidOptions (xmlschemas.h)
const VAL_VC_I_CREATE: c_int = 1 << 0;
const VAL_XSI_ASSEMBLE: c_int = 1 << 1;
const VAL_OPTIONS_MASK: c_int = VAL_VC_I_CREATE | VAL_XSI_ASSEMBLE;


// ═══════════════════════════════════════════════════════════════════════════════
// Small helpers
// ═══════════════════════════════════════════════════════════════════════════════















// ═══════════════════════════════════════════════════════════════════════════════
// Value allocation / ownership helpers
// ═══════════════════════════════════════════════════════════════════════════════






// ═══════════════════════════════════════════════════════════════════════════════
// Error dispatch helpers
// ═══════════════════════════════════════════════════════════════════════════════

/// Dispatch accumulated validation errors to the callbacks registered on a
/// validation context (both the plain and the structured handler).
///
/// # SAFETY
///
/// - `ctxt_addr` must be the address of an `XsdValidCtxt` that a caller
///   registered state for; otherwise this is a no-op.
pub(crate) fn dispatch_valid_errors(
    ctxt_addr: usize,
    errors: &[crate::libxml2::xml::schemas::XsdValidationError],
) {
    let state = {
        let guard = VALID_STATES.lock();
        guard.get(&ctxt_addr).copied()
    }
    .unwrap_or_default();
    for err in errors {
        // Schema validity messages end with a newline (xmlschemas.c
        // xmlSchemaErr4Line formats them with "\n").
        let mut text = err.message.clone().into_bytes();
        if text.last() != Some(&b'\n') {
            text.push(b'\n');
        }
        // SAFETY: the handlers were registered through
        // xmlSchemaSetValidErrors / xmlSchemaSetValidStructuredErrors;
        // `err.node` is NULL or a node of the validated document.
        unsafe {
            crate::libxml2::xml::errors::raise_ctxt_error(
                state.serror,
                state.sctx as *mut c_void,
                state.err,
                state.ctx as *mut c_void,
                ctxt_addr as *mut c_void,
                err.node,
                XML_FROM_SCHEMASV,
                err.code,
                xmlErrorLevel::XML_ERR_ERROR as c_int,
                state.filename as *const c_char,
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

/// Dispatch a single error message through a parser context's callbacks.
///
/// The message is NUL-terminated for the C callback. UPSTREAM-PARITY: schema
/// parser diagnostics end with a newline; PHP's libxml error handler only
/// RAISES messages that carry a trailing newline
/// (php_libxml_internal_error_handler_ex), so a newline is appended when
/// missing.
///
/// # SAFETY
///
/// - `ctxt_addr` must be the address of a parser context that a caller
///   registered state for; otherwise this is a no-op.
pub(crate) fn dispatch_parser_error(ctxt_addr: usize, msg: &str) {
    let state = {
        let guard = PARSER_STATES.lock();
        guard.get(&ctxt_addr).copied()
    }
    .unwrap_or_default();
    let mut text = msg.as_bytes().to_vec();
    if text.last() != Some(&b'\n') {
        text.push(b'\n');
    }
    // SAFETY: the handlers were registered through xmlSchemaSetParserErrors /
    // xmlSchemaSetParserStructuredErrors.
    unsafe {
        crate::libxml2::xml::errors::raise_ctxt_error(
            state.serror,
            state.sctx as *mut c_void,
            state.err,
            state.ctx as *mut c_void,
            ctxt_addr as *mut c_void,
            ptr::null_mut(),
            XML_FROM_SCHEMASP,
            0,
            xmlErrorLevel::XML_ERR_ERROR as c_int,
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

// ═══════════════════════════════════════════════════════════════════════════════
// Document serialization helpers
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemastypes.h — initialization / built-in types
// ═══════════════════════════════════════════════════════════════════════════════







// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemastypes.h — string whitespace helpers
// ═══════════════════════════════════════════════════════════════════════════════



// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemastypes.h — value objects
// ═══════════════════════════════════════════════════════════════════════════════











// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemastypes.h — canonical values
// ═══════════════════════════════════════════════════════════════════════════════



// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemastypes.h — facets
// ═══════════════════════════════════════════════════════════════════════════════










// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemastypes.h — predefined-type validation
// ═══════════════════════════════════════════════════════════════════════════════




// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemastypes.h — value comparison
// ═══════════════════════════════════════════════════════════════════════════════



// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemastypes.h — free functions for types/wildcards
// ═══════════════════════════════════════════════════════════════════════════════



// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemas.h — parser context
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemas.h — validation context
// ═══════════════════════════════════════════════════════════════════════════════




/// Set validation options.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlSchemaSetValidOptions(xmlSchemaValidCtxt *ctxt, int options);
/// ```
///
/// Accepts `XML_SCHEMA_VAL_VC_I_CREATE` and `XML_SCHEMA_VAL_XSI_ASSEMBLE`
/// (stored for the context; the internal engine does not branch on them).
/// Returns 0 on success, -1 if `ctxt` is NULL or the options are invalid.
///
/// # SAFETY
///
/// - `ctxt` must be a validation context created by this crate.
#[no_mangle]
pub unsafe extern "C" fn xmlSchemaSetValidOptions(
    ctxt: *mut xmlSchemaValidCtxt,
    options: c_int,
) -> c_int {
    if ctxt.is_null() {
        return -1;
    }
    if options & !VAL_OPTIONS_MASK != 0 {
        return -1;
    }
    VALID_STATES
        .lock()
        .entry(ctxt as usize)
        .or_default()
        .options = options;
    0
}






// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemas.h — validation entry points
// ═══════════════════════════════════════════════════════════════════════════════




// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemas.h — SAX plug
// ═══════════════════════════════════════════════════════════════════════════════



// ═══════════════════════════════════════════════════════════════════════════════
// xmlschemas.h — schema dump
// ═══════════════════════════════════════════════════════════════════════════════





