// Derived from libxml2 2.15.3 SAX2.c, xpath.c, parser.c, tree.c and entities.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_xml2.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! C ABI exports for libxml2.so.2 — no_mangle extern "C" functions (§1, §16).
//!
//! This module contains all `#[no_mangle] pub extern "C"` function definitions
//! that form the public ABI of libxml2.so.2. Every function here corresponds to
//! a function in the upstream libxml2 headers.
//!
//! # Phase 1 status
//!
//! Complete — all major ABI entry points are implemented. Functions that require
//! modules not yet implemented (tree, parser, etc.) call into those modules,
//! which will be filled in as Phase 1 continues.
//!
//! # Organization
//!
//! Exports are grouped by subsystem in the order they appear in upstream headers:
//!
//! 1. Initialization / Cleanup
//! 2. Version
//! 3. Memory / Allocator
//! 4. Error handling
//! 5. String utilities
//! 6. Tree (document, node, attribute, namespace, DTD, entity)
//! 7. Parser (SAX, DOM, push, reader)
//! 8. I/O
//! 9. Dictionary
//! 10. Hash table
//! 11. List
//! 12. Buffer
//! 13. Encoding
//! 14. XPath
//! 15. XInclude
//! 16. Catalog
//! 17. HTML
//! 18. Debug/misc
//!
//! # Upstream contract
//!
//! The parity target is the complete libxml2.so.2 export surface of the oracle
//! DSO (libxml2 2.15.3): `globals.c`, `parser.c`, `threads.c`, `encoding.c`,
//! `xmlmemory.c` and `xmlstring.c` entry points with upstream header
//! signatures. Residuals R-000116, R-000117, R-000132, R-000133, R-000135,
//! R-000136, R-000138, R-000157, R-000161, R-000162, R-000163, R-000164 and
//! R-000165 all touch this module.
//!
//! # Conceptual behavior
//!
//! This module implements the core libxml2 ABI: init/cleanup, version, memory,
//! error handling, string utilities, tree/document construction, parser entry
//! points, I/O, dict/hash/list, buffer, encoding, XPath and catalog — grouped
//! by subsystem in upstream header order. Functions needing the engine call
//! into `src/xml/*`; the rest are faithful ports.
//!
//! # Ownership & safety invariants
//!
//! Ownership follows OWNERSHIP_ATLAS: docs/nodes/strings returned to C are
//! caller-owned (freed with the documented xmlFree-family); `xmlReadMemory`/
//! `xmlCtxtRead*` propagate the URL into the owned input filename (R-000161);
//! the error channel routes through the exported handler slots
//! (R-000161/R-000163). The deprecated init/cleanup no-ops are deliberate:
//! upstream bodies are empty (R-000138).
//!
//! # Historical quirks & epochs
//!
//! QUIRK-0001: 2.9.0 default parser limits (commit `52d8ade7`); E-002/E-005:
//! parse-error diagnostics and exit codes across 2.9.10-2.13.0; R-000138: the
//! deprecated no-op entry points dispositioned as the oracles own behavior;
//! R-000161: the five wrong default values fixed (e.g. `xmlParserVersion` =
//! `21503-GITv2.15.3`); R-000162: allocator entry points exported as DATA;
//! R-000157: iconv-only encodings report XML_ERR_UNSUPPORTED_ENCODING (no
//! iconv backend — OPEN residual, UNRESOLVED since 11.1-Z.1: the executed
//! Iconv+ICU-enabled oracle serves those encodings, so closing requires an
//! iconv/ICU backend rather than a waiver).
//!
//! # Deliberate oddities
//!
//! The no-op init/cleanup exports (R-000138), the `xmlGenericError`/
//! `xsltGenericError` variadic asm stderr printers (R-000161), and the
//! XML_ERR_UNSUPPORTED_ENCODING divergence for iconv/ICU-only encodings
//! (R-000157, OPEN/UNRESOLVED) are the deliberate oddities of this module.
//!
//! # Proving courts
//!
//! ABI-DATA, ALLOCATOR, GLOBAL-STATE, PARSER and THREADING court families;
//! the data-ABI probes (CALLBACK-001, ERROR-001, TREE-001, ENCODING-001, ...)
//! require byte-identical output vs the oracle DSO; DSO-LOADER and
//! HEADER-COMPILE close the surface.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to delete the deprecated no-op exports as dead
//! code — R-000138 records they ARE the upstream observable behavior and
//! downstream linking depends on them. Another shortcut, defaulting
//! `xmlGenericError` to NULL instead of the variadic stderr printer, is the
//! pre-R-000161 state that broke counting handlers (err-count 1 vs oracle 6).
//! Both must not be simplified.

#![allow(non_snake_case)]
#![allow(unused_variables)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

// SAFETY-SCOPE: EXPORT-XML2-MECHANICAL-001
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
use std::ffi::{CStr, CString};
use std::mem::size_of;
use std::os::raw::{c_char, c_int, c_long, c_uint, c_ulong};

use crate::libxml2::xml::xpath::ast::CompiledExpr;
use crate::libxml2::xml::xpath::context::{BoxedXPathFunction, XPathContext};
use crate::libxml2::xml::xpath::types::{NodeSet, XPathValue};

use crate::libxml2::abi::allocator::*;
use crate::libxml2::abi::callbacks::*;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::*;

// ═══════════════════════════════════════════════════════════════════════════════
// 1. Initialization / Cleanup
// ═══════════════════════════════════════════════════════════════════════════════

/// Initialize the parser library.
///
/// Must be called before any other libxml2 functions.
/// Safe to call multiple times (reference-counted in modern libxml2).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlInitParser(void);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlInitParser() {
    crate::libxml2::c_heap(|| {
        crate::libxml2::internal::globals::init_parser();
    })
}

/// Initialize the global variables module (upstream globals.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlInitGlobals(void);
/// ```
///
/// Upstream `xmlInitGlobals` (globals.c) is called once to initialize the
/// global variable defaults. The candidate's globals are initialized
/// statically/on first use, so this is a no-op that exists for ABI
/// compatibility.
#[no_mangle]
pub const unsafe extern "C" fn xmlInitGlobals() {
    // Globals are statically initialized in the candidate.
}

/// Upstream `xmlInitializeGlobalState` (globals.c) — initializes a
/// `xmlGlobalState` struct; the candidate keeps no global-state struct, so
/// this is a no-op for ABI compatibility.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlInitializeGlobalState(xmlGlobalStatePtr gs);
/// ```
#[no_mangle]
pub const unsafe extern "C" fn xmlInitializeGlobalState(_gs: *mut c_void) {
    // No-op: the candidate's globals are statically initialized.
    // R-000138: upstream globals.c body is empty (lazy init); the no-op
    // IS the oracle behavior, so this must never become a real initializer.
}

/// Upstream `xmlInitializeDict` (dict.c) — ensures the dictionary
/// subsystem is initialized; no-op in the candidate (lazy init).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlInitializeDict(void);
/// ```
#[no_mangle]
pub const extern "C" fn xmlInitializeDict() -> c_int {
    // R-000138: upstream dict.c xmlInitializeDict is an empty body after lazy
    // init; returning 0 is the oracle observable behavior.
    0
}

/// Upstream `xmlInitializePredefinedEntities` (entities.c) — the
/// predefined entities (&amp; &lt; &gt; &quot; &apos;) are built lazily by
/// the candidate; no-op.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlInitializePredefinedEntities(void);
/// ```
#[no_mangle]
pub const extern "C" fn xmlInitializePredefinedEntities() {
    // No-op: predefined entities are resolved on demand.
}

/// Upstream `xmlCleanupPredefinedEntities` (entities.c) — no-op in the
/// candidate (no global entity table to release).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlCleanupPredefinedEntities(void);
/// ```
#[no_mangle]
pub const extern "C" fn xmlCleanupPredefinedEntities() {
    // No-op.
}

/// Upstream `xmlDefaultSAXHandlerInit` (SAX2.c) — fills the
/// `xmlDefaultSAXHandler` global. The candidate's default handler is built
/// on demand; this initializes the exported default-handler global when it
/// is added (currently tracked in R-000135). No-op for now.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlDefaultSAXHandlerInit(void);
/// ```
#[no_mangle]
pub const extern "C" fn xmlDefaultSAXHandlerInit() {
    // The candidate builds default handlers on demand; the exported
    // xmlDefaultSAXHandler global is part of the R-000135 data closure.
}

/// The current default SAX version (2), stored as an atomic so callers can
/// query it without taking a lock.
static SAX2_DEFAULT_VERSION: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(2);
/// Set the default SAX version (upstream SAX2.c `xmlSAXDefaultVersion`):
/// returns the previous default; -1 when the version is not 1 or 2.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlSAXDefaultVersion(int version);
/// ```
#[no_mangle]
pub extern "C" fn xmlSAXDefaultVersion(version: c_int) -> c_int {
    crate::libxml2::c_heap(|| {
        use core::sync::atomic::Ordering;
        let ret = SAX2_DEFAULT_VERSION.load(Ordering::Relaxed);
        if version != 1 && version != 2 {
            return -1;
        }
        SAX2_DEFAULT_VERSION.store(version, Ordering::Relaxed);
        ret
    })
}

/// Initialize a SAX handler for a given SAX version (upstream SAX2.c
/// `xmlSAXVersion`): fills the handler with the default callbacks and sets
/// `initialized` (XML_SAX2_MAGIC for version 2, 1 for version 1).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlSAXVersion(xmlSAXHandler *hdlr, int version);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSAXVersion(
    hdlr: *mut crate::libxml2::abi::structs::_xmlSAXHandler,
    version: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if hdlr.is_null() {
            return -1;
        }
        if version != 1 && version != 2 {
            return -1;
        }
        // SAFETY: hdlr is non-NULL and writable.
        unsafe {
            crate::libxml2::xml::sax::dispatch::xmlSAX2InitDefaultSAXHandler(hdlr);
            let h = &mut *hdlr;
            if version == 2 {
                h.initialized = crate::libxml2::abi::constants::XML_SAX2_MAGIC as c_uint;
            } else {
                h.initialized = 1;
            }
        }
        0
    })
}

/// Upstream `xmlHasFeature` (parser.c): returns 1 when the library was
/// compiled with the requested feature. The candidate enables the full
/// feature set (see include/libxml/xmlversion.h), so every known feature
/// reports 1; unknown features report 0.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlHasFeature(xmlFeature feature);
/// ```
#[no_mangle]
pub extern "C" fn xmlHasFeature(feature: c_int) -> c_int {
    crate::libxml2::c_heap(|| {
        // xmlFeature enum values (upstream xmlversion.h): XML_WITH_* run 1..24
        // (XML_WITH_THREAD=1 ... XML_WITH_MODULES=24).
        if (1..=24).contains(&feature) {
            1
        } else {
            0
        }
    })
}

/// Clean up the global variables module (upstream globals.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlCleanupGlobals(void);
/// ```
///
/// Upstream `xmlCleanupGlobals` frees the global defaults. The candidate
/// keeps globals alive for the process lifetime (repeated init/cleanup is
/// reference-counted); no-op for ABI compatibility.
#[no_mangle]
pub const unsafe extern "C" fn xmlCleanupGlobals() {
    // The candidate's globals are process-lifetime statics.
}

/// Clean up the parser library.
///
/// Should be called when the library is no longer needed.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlCleanupParser(void);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCleanupParser() {
    crate::libxml2::c_heap(|| {
        crate::libxml2::internal::globals::cleanup_parser();
    })
}

/// Create a simple mutex (upstream threads.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlMutexPtr xmlNewMutex(void);
/// ```
#[no_mangle]
pub extern "C" fn xmlNewMutex() -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::threads::new_mutex())
}

/// Free a simple mutex (upstream threads.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeMutex(xmlMutexPtr tok);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeMutex(tok: *mut c_void) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::threads::free_mutex(tok);
    })
}

/// Lock a simple mutex (upstream threads.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlMutexLock(xmlMutexPtr tok);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlMutexLock(tok: *mut c_void) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::threads::mutex_lock(tok);
    })
}

/// Unlock a simple mutex (upstream threads.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlMutexUnlock(xmlMutexPtr tok);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlMutexUnlock(tok: *mut c_void) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::threads::mutex_unlock(tok);
    })
}

/// Create a recursive mutex (upstream threads.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlRMutexPtr xmlNewRMutex(void);
/// ```
#[no_mangle]
pub extern "C" fn xmlNewRMutex() -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::threads::new_rmutex())
}

/// Free a recursive mutex (upstream threads.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeRMutex(xmlRMutexPtr tok);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeRMutex(tok: *mut c_void) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::threads::free_rmutex(tok);
    })
}

/// Lock a recursive mutex (upstream threads.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlRMutexLock(xmlRMutexPtr tok);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlRMutexLock(tok: *mut c_void) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::threads::rmutex_lock(tok);
    })
}

/// Unlock a recursive mutex (upstream threads.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlRMutexUnlock(xmlRMutexPtr tok);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlRMutexUnlock(tok: *mut c_void) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::threads::rmutex_unlock(tok);
    })
}

/// Check the thread-local storage (upstream threads.h `xmlCheckThreadLocalStorage`):
/// returns 0 when TLS is functional, -1 otherwise. The candidate uses Rust
/// thread-locals which are always functional.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCheckThreadLocalStorage(void);
/// ```
#[no_mangle]
pub const extern "C" fn xmlCheckThreadLocalStorage() -> c_int {
    // R-000138: upstream threads.c body is empty (TLS always works); 0 is the
    // oracle observable behavior, not a stub.
    0
}

/// Initialize threading support.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlInitThreads(void);
/// ```
///
/// Upstream threads.h declares `void xmlInitThreads(void)` (11.1-Z.3
/// signature court: the pre-Z.3 candidate returned `int`).
#[no_mangle]
pub unsafe extern "C" fn xmlInitThreads() {
    crate::libxml2::c_heap(|| {
        let _ = unsafe { crate::libxml2::internal::globals::init_threads() };
    })
}

/// Clean up threading support.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlCleanupThreads(void);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCleanupThreads() {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::threads::cleanup_threads();
    })
}

/// Check whether the library has been initialized.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlIsInitialized(void);
/// ```
#[no_mangle]
pub extern "C" fn xmlIsInitialized() -> c_int {
    crate::libxml2::c_heap(|| {
        if crate::libxml2::abi::versioning::is_initialized() {
            1
        } else {
            0
        }
    })
}

/// Initialize a set of threads (libxml2 compat).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlInitThreads(void);
/// ```
/// This is an alias.
#[no_mangle]
pub const unsafe extern "C" fn xmlLockLibrary() {
    crate::libxml2::xml::threads::lock_library();
}

/// Unlock the library (libxml2 compat).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlUnlockLibrary(void);
/// ```
#[no_mangle]
pub const unsafe extern "C" fn xmlUnlockLibrary() {
    crate::libxml2::xml::threads::unlock_library();
}

// ═══════════════════════════════════════════════════════════════════════════════
// 4. Error Handling
// ═══════════════════════════════════════════════════════════════════════════════

/// Set the generic error handler.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlSetGenericErrorFunc(void *ctx, xmlGenericErrorFunc handler);
/// ```
///
/// # SAFETY
///
/// - `handler` must be a valid function pointer or NULL (to reset to default).
/// - If non-NULL, the handler may be called at any time with `ctx`.
#[no_mangle]
pub unsafe extern "C" fn xmlSetGenericErrorFunc(
    ctx: *mut c_void,
    handler: Option<crate::libxml2::abi::callbacks::xmlGenericErrorFunc>,
) {
    crate::libxml2::c_heap(|| {
        // SAFETY: Delegates to xml::errors with same safety contract.
        unsafe { crate::libxml2::xml::errors::set_generic_error_func(ctx, handler) };
    })
}

/// Set the structured error handler.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlSetStructuredErrorFunc(void *ctx, xmlStructuredErrorFunc handler);
/// ```
///
/// # SAFETY
///
/// - `handler` must be a valid function pointer or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlSetStructuredErrorFunc(
    ctx: *mut c_void,
    handler: Option<xmlStructuredErrorFunc>,
) {
    crate::libxml2::c_heap(|| {
        // SAFETY: Delegates to xml::errors with same safety contract.
        unsafe { crate::libxml2::xml::errors::set_structured_error_func(ctx, handler) };
    })
}

/// Get the last error for the current thread.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlErrorPtr xmlGetLastError(void);
/// ```
///
/// Returns a pointer to the last error, or NULL if no error occurred.
/// The returned pointer is valid until the next libxml2 call in this thread.
#[no_mangle]
pub extern "C" fn xmlGetLastError() -> *mut _xmlError {
    // UPSTREAM-PARITY (libxml2 2.9.14 error.c): NULL while the record's
    // code is XML_ERR_OK.
    crate::libxml2::c_heap(|| {
        let e = crate::libxml2::xml::errors::get_last_error();
        // SAFETY: e is NULL or the thread's live record.
        if e.is_null() || unsafe { (*e).code } == 0 {
            core::ptr::null_mut()
        } else {
            e
        }
    })
}

/// Get a copy of the last error for the current thread.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlErrorPtr xmlCopyError(xmlErrorPtr from, xmlErrorPtr to);
/// ```
///
/// Copies `from` into `to`. Returns 0 on success, -1 on error.
///
/// # SAFETY
///
/// - `from` and `to` must be valid pointers to `_xmlError` structs, or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlCopyError(from: *const _xmlError, to: *mut _xmlError) -> c_int {
    crate::libxml2::c_heap(|| {
        // SAFETY: Delegates to xml::errors with same safety contract.
        unsafe { crate::libxml2::xml::errors::copy_error(from, to) }
    })
}

/// Reset an error structure.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlResetError(xmlErrorPtr err);
/// ```
///
/// # SAFETY
///
/// - `err` must be a valid pointer to `_xmlError`, or NULL.
#[no_mangle]
pub const unsafe extern "C" fn xmlResetError(err: *mut _xmlError) {
    // SAFETY: Delegates to xml::errors with same safety contract.
    unsafe { crate::libxml2::xml::errors::reset_error(err) };
}

/// Raise a structured error.
///
/// This is called internally when an error occurs. It updates the last error
/// and invokes the structured error handler if one is set.
///
/// # SAFETY
///
/// - `ctxt` may be NULL (context of the error).
/// - `domain`, `code`, `level`: valid error codes.
/// - `msg` must be a valid C string or NULL.
/// - `file` must be a valid C string or NULL.
/// - `str1`, `str2`, `str3`: error-related strings (may be NULL).
#[no_mangle]
pub unsafe extern "C" fn xmlRaiseError(
    ctxt: *mut c_void,
    ctxt2: *mut c_void,
    ctxt3: *mut c_void,
    ctxt4: *mut c_void,
    ctxt5: *mut c_void,
    domain: c_int,
    code: c_int,
    level: c_int,
    file: *const c_char,
    line: c_int,
    str1: *const c_char,
    str2: *const c_char,
    str3: *const c_char,
    int1: c_int,
    int2: c_int,
    msg: *const c_char,
) {
    crate::libxml2::c_heap(|| {
        // SAFETY: Delegates to xml::errors with same safety contract.
        unsafe {
            crate::libxml2::xml::errors::raise_error(
                ctxt, ctxt2, ctxt3, ctxt4, ctxt5, domain, code, level, file, line, str1, str2,
                str3, int1, int2, msg,
            );
        }
    })
}

/// Remove any error from the last error stack.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlResetLastError(void);
/// ```
#[no_mangle]
pub extern "C" fn xmlResetLastError() {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::errors::reset_last_error();
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 5. String Utilities
// ═══════════════════════════════════════════════════════════════════════════════

/// Duplicate a string using xmlChar.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlStrdup(const xmlChar *cur);
/// ```
///
/// # SAFETY
///
/// - `cur` must be a valid null-terminated xmlChar string or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlStrdup(cur: *const xmlChar) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if cur.is_null() {
            return ptr::null_mut();
        }
        let len = unsafe { xmlStrlen(cur) };
        let size = len + 1;
        let new_ptr = unsafe { xmlMallocImpl(size as usize) };
        if new_ptr.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            ptr::copy_nonoverlapping(cur, new_ptr as *mut u8, size as usize);
        }
        new_ptr as *mut xmlChar
    })
}

/// Duplicate a substring.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlStrndup(const xmlChar *cur, int len);
/// ```
///
/// # SAFETY
///
/// - `cur` must be a valid pointer or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlStrndup(cur: *const xmlChar, len: c_int) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        // UPSTREAM-PARITY (xmlstring.c xmlStrndup): a NEGATIVE length means
        // strlen; length 0 still allocates a 1-byte NUL string (never NULL) —
        // xmlNewTextLen("", 0) depends on it so an empty text node keeps its
        // content and survives xmlAddChild (php textContent = NULL writes an
        // empty text child; serialization then prints <e></e>, not <e/>).
        if cur.is_null() || len < 0 {
            return ptr::null_mut();
        }
        let size = len as usize + 1;
        let new_ptr = unsafe { xmlMallocImpl(size) };
        if new_ptr.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            ptr::copy_nonoverlapping(cur, new_ptr as *mut u8, len as usize);
            *(new_ptr.add(len as usize) as *mut u8) = 0;
        }
        new_ptr as *mut xmlChar
    })
}

/// Get the length of an xmlChar string.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlStrlen(const xmlChar *str);
/// ```
///
/// # SAFETY
///
/// - `str` must be a valid null-terminated string or NULL (returns 0).
#[no_mangle]
pub unsafe extern "C" fn xmlStrlen(str: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| {
        if str.is_null() {
            return 0;
        }
        unsafe { libc::strlen(str as *const c_char) as c_int }
    })
}

/// Find the first occurrence of a character in a string (upstream tree.c
/// `xmlStrchr`): returns a pointer to the first occurrence or NULL.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// const xmlChar *xmlStrchr(const xmlChar *str, xmlChar val);
/// ```
///
/// # SAFETY
///
/// - `str` must be a valid null-terminated string or NULL.
#[no_mangle]
pub const unsafe extern "C" fn xmlStrchr(str: *const xmlChar, val: xmlChar) -> *const xmlChar {
    if str.is_null() {
        return ptr::null();
    }
    unsafe {
        let mut cur = str;
        while *cur != 0 {
            if *cur == val {
                return cur;
            }
            cur = cur.add(1);
        }
        ptr::null()
    }
}

/// Compare two xmlChar strings.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlStrcmp(const xmlChar *str1, const xmlChar *str2);
/// ```
///
/// Returns 0 if equal, <0 if str1 < str2, >0 if str1 > str2.
/// NULL-safe: NULL sorts before any non-NULL string.
#[no_mangle]
pub unsafe extern "C" fn xmlStrcmp(str1: *const xmlChar, str2: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| {
        if str1.is_null() && str2.is_null() {
            return 0;
        }
        if str1.is_null() {
            return -1;
        }
        if str2.is_null() {
            return 1;
        }
        unsafe { libc::strcmp(str1 as *const c_char, str2 as *const c_char) as c_int }
    })
}

/// Compare two xmlChar strings up to a given length.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlStrncmp(const xmlChar *str1, const xmlChar *str2, int len);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlStrncmp(
    str1: *const xmlChar,
    str2: *const xmlChar,
    len: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if len <= 0 {
            return 0;
        }
        if str1.is_null() && str2.is_null() {
            return 0;
        }
        if str1.is_null() {
            return -1;
        }
        if str2.is_null() {
            return 1;
        }
        unsafe {
            libc::strncmp(str1 as *const c_char, str2 as *const c_char, len as usize) as c_int
        }
    })
}

/// Case-insensitive comparison of two xmlChar strings.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlStrcasecmp(const xmlChar *str1, const xmlChar *str2);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlStrcasecmp(str1: *const xmlChar, str2: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| {
        if str1.is_null() && str2.is_null() {
            return 0;
        }
        if str1.is_null() {
            return -1;
        }
        if str2.is_null() {
            return 1;
        }
        unsafe { libc::strcasecmp(str1 as *const c_char, str2 as *const c_char) as c_int }
    })
}

/// Case-insensitive comparison with length limit.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlStrncasecmp(const xmlChar *str1, const xmlChar *str2, int len);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlStrncasecmp(
    str1: *const xmlChar,
    str2: *const xmlChar,
    len: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if len <= 0 {
            return 0;
        }
        if str1.is_null() && str2.is_null() {
            return 0;
        }
        if str1.is_null() {
            return -1;
        }
        if str2.is_null() {
            return 1;
        }
        unsafe {
            libc::strncasecmp(str1 as *const c_char, str2 as *const c_char, len as usize) as c_int
        }
    })
}

/// Check if two xmlChar strings are equal.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlStrEqual(const xmlChar *str1, const xmlChar *str2);
/// ```
///
/// Returns 1 if equal, 0 if not. NULL-safe.
#[no_mangle]
pub unsafe extern "C" fn xmlStrEqual(str1: *const xmlChar, str2: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| {
        if str1.is_null() && str2.is_null() {
            return 1;
        }
        if str1.is_null() || str2.is_null() {
            return 0;
        }
        unsafe { (libc::strcmp(str1 as *const c_char, str2 as *const c_char) == 0) as c_int }
    })
}

/// Build a QName (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlBuildQName(const xmlChar *ncname, const xmlChar *prefix,
///                        xmlChar *memory, int len);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlBuildQName(
    ncname: *const xmlChar,
    prefix: *const xmlChar,
    memory: *mut xmlChar,
    len: c_int,
) -> *mut xmlChar {
    crate::libxml2::c_heap(|| crate::libxml2::xml::string::build_qname(ncname, prefix, memory, len))
}

/// Split a QName into prefix + local part (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlSplitQName2(const xmlChar *name, xmlChar **prefix);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSplitQName2(
    name: *const xmlChar,
    prefix: *mut *mut xmlChar,
) -> *mut xmlChar {
    // libxml2 2.9.14's xmlSplitQName2, through the crate's port.
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::abi::port_bridge::split_qname2(name, prefix)
    })
}

/// Return a pointer to the local part of a QName, filling `*len` with the
/// prefix length (upstream tree.h — R-000176, the candidate previously
/// returned the prefix length as an int).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// const xmlChar *xmlSplitQName3(const xmlChar *name, int *len);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSplitQName3(name: *const xmlChar, len: *mut c_int) -> *mut xmlChar {
    crate::libxml2::c_heap(|| crate::libxml2::xml::string::split_qname3(name, len))
}

/// Split a QName into prefix + local part (upstream parserInternals.h
/// `xmlSplitQName(ctxt, name, prefix)` — the `ctxt` first argument is part
/// of the ABI; R-000176, the candidate previously exported the 2-argument
/// tree.h `xmlSplitQName2` form under this name).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlSplitQName(xmlParserCtxt *ctxt, const xmlChar *name,
///                        xmlChar **prefix);
/// ```
///
/// `ctxt` is accepted for ABI parity; upstream uses it only for the name-
/// length limit and error reporting (candidate: parser-side error model).
#[no_mangle]
pub unsafe extern "C" fn xmlSplitQName(
    _ctxt: *mut _xmlParserCtxt,
    name: *const xmlChar,
    prefix: *mut *mut xmlChar,
) -> *mut xmlChar {
    crate::libxml2::c_heap(|| crate::libxml2::xml::string::split_qname2(name, prefix))
}

/// Count UTF-8 characters (upstream xmlstring.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlUTF8Strlen(const xmlChar *utf);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlUTF8Strlen(utf: *const xmlChar) -> c_int {
    // libxml2 2.9.14's xmlUTF8Strlen, through the crate's port.
    unsafe { crate::libxml2::abi::port_bridge::utf8_strlen(utf) }
}

/// Size in bytes of a UTF-8 sequence (upstream xmlstring.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlUTF8Size(const xmlChar *utf);
/// ```
#[no_mangle]
pub const unsafe extern "C" fn xmlUTF8Size(utf: *const xmlChar) -> c_int {
    crate::libxml2::xml::string::utf8_size(utf)
}

/// Check UTF-8 validity (upstream xmlstring.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCheckUTF8(const unsigned char *utf);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCheckUTF8(utf: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::string::check_utf8(utf))
}

/// Check if an xmlChar string equals a qualified name.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlStrQEqual(const xmlChar *pref, const xmlChar *name, const xmlChar *str);
/// ```
///
/// Returns 1 if `pref:name` equals `str`, 0 otherwise.
/// `pref` may be NULL (compares only name).
#[no_mangle]
pub unsafe extern "C" fn xmlStrQEqual(
    pref: *const xmlChar,
    name: *const xmlChar,
    str: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if name.is_null() || str.is_null() {
            return 0;
        }
        if pref.is_null() {
            return unsafe { xmlStrEqual(name, str) };
        }
        // Compare "pref:name" with str
        let pref_len = unsafe { xmlStrlen(pref) };
        let name_len = unsafe { xmlStrlen(name) };
        let total_len = pref_len + 1 + name_len;
        let str_len = unsafe { xmlStrlen(str) };
        if total_len != str_len {
            return 0;
        }
        // Compare prefix part
        if unsafe {
            libc::strncmp(
                pref as *const c_char,
                str as *const c_char,
                pref_len as usize,
            )
        } != 0
        {
            return 0;
        }
        // Check colon
        if unsafe { *str.add(pref_len as usize) } != b':' as xmlChar {
            return 0;
        }
        // Compare name part
        (unsafe {
            libc::strncmp(
                name as *const c_char,
                str.add((pref_len + 1) as usize) as *const c_char,
                name_len as usize,
            ) == 0
        }) as c_int
    })
}

/// Concatenate two strings.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlStrcat(xmlChar *cur, const xmlChar *add);
/// ```
///
/// # SAFETY
///
/// - `cur` must be a valid xmlMalloc'd string or NULL.
/// - `add` must be a valid string or NULL.
/// - If `cur` is NULL, behaves like xmlStrdup(add).
#[no_mangle]
pub unsafe extern "C" fn xmlStrcat(cur: *mut xmlChar, add: *const xmlChar) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if add.is_null() {
            return cur;
        }
        if cur.is_null() {
            return unsafe { xmlStrdup(add) };
        }
        let cur_len = unsafe { xmlStrlen(cur) } as usize;
        let add_len = unsafe { xmlStrlen(add) } as usize;
        let new_size = cur_len + add_len + 1;
        let new_ptr = unsafe { xmlReallocImpl(cur as *mut c_void, new_size) };
        if new_ptr.is_null() {
            // UPSTREAM-PARITY (xmlstring.c xmlStrcat -> xmlStrncat): on realloc
            // failure upstream frees `cur` and returns NULL — the caller must
            // not touch `cur` afterwards (HOSTILE-ALLOCATOR H4).
            unsafe { xmlFreeImpl(cur as *mut c_void) };
            return ptr::null_mut();
        }
        unsafe {
            ptr::copy_nonoverlapping(add, (new_ptr as *mut u8).add(cur_len), add_len);
            *((new_ptr as *mut u8).add(cur_len + add_len)) = 0;
        }
        new_ptr as *mut xmlChar
    })
}

/// Concatenate up to `len` characters.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlStrncat(xmlChar *cur, const xmlChar *add, int len);
/// ```
///
/// # SAFETY
///
/// Same as xmlStrcat, but only copies up to `len` characters from `add`.
#[no_mangle]
pub unsafe extern "C" fn xmlStrncat(
    cur: *mut xmlChar,
    add: *const xmlChar,
    len: c_int,
) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if add.is_null() || len <= 0 {
            return cur;
        }
        let len = len as usize;
        if cur.is_null() {
            return unsafe { xmlStrndup(add, len as c_int) };
        }
        let cur_len = unsafe { xmlStrlen(cur) } as usize;
        let new_size = cur_len + len + 1;
        let new_ptr = unsafe { xmlReallocImpl(cur as *mut c_void, new_size) };
        if new_ptr.is_null() {
            // UPSTREAM-PARITY (xmlstring.c xmlStrncat): on realloc failure
            // upstream frees `cur` and returns NULL — the caller must not touch
            // `cur` afterwards (HOSTILE-ALLOCATOR H4).
            unsafe { xmlFreeImpl(cur as *mut c_void) };
            return ptr::null_mut();
        }
        unsafe {
            ptr::copy_nonoverlapping(add, (new_ptr as *mut u8).add(cur_len), len);
            *((new_ptr as *mut u8).add(cur_len + len)) = 0;
        }
        new_ptr as *mut xmlChar
    })
}

/// Create a new string by concatenating up to `len` characters.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlStrncatNew(const xmlChar *str1, const xmlChar *str2, int len);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlStrncatNew(
    str1: *const xmlChar,
    str2: *const xmlChar,
    len: c_int,
) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        let mut result: *mut xmlChar = ptr::null_mut();
        if !str1.is_null() {
            result = unsafe { xmlStrdup(str1) };
        }
        if !str2.is_null() && len > 0 {
            result = unsafe { xmlStrncat(result, str2, len) };
        }
        result
    })
}

/// Copy a string.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlStrcpy(xmlChar *dst, const xmlChar *src);
/// ```
///
/// # SAFETY
///
/// - `dst` must be a valid xmlMalloc'd buffer large enough to hold `src`.
/// - `src` must be a valid string.
#[no_mangle]
pub unsafe extern "C" fn xmlStrcpy(dst: *mut xmlChar, src: *const xmlChar) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if dst.is_null() || src.is_null() {
            return dst;
        }
        let len = unsafe { xmlStrlen(src) } as usize + 1;
        unsafe {
            ptr::copy_nonoverlapping(src, dst, len);
        }
        dst
    })
}

/// Copy up to `len` characters.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlStrncpy(xmlChar *dst, const xmlChar *src, int len);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlStrncpy(
    dst: *mut xmlChar,
    src: *const xmlChar,
    len: c_int,
) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if dst.is_null() || src.is_null() || len <= 0 {
            return dst;
        }
        let len = len as usize;
        let src_len = unsafe { xmlStrlen(src) } as usize;
        let copy_len = if src_len < len { src_len } else { len - 1 };
        unsafe {
            ptr::copy_nonoverlapping(src, dst, copy_len);
            *dst.add(copy_len) = 0;
        }
        dst
    })
}

/// Extract a substring.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlStrsub(const xmlChar *str, int start, int len);
/// ```
///
/// Returns a newly allocated substring, or NULL on error.
#[no_mangle]
pub unsafe extern "C" fn xmlStrsub(str: *const xmlChar, start: c_int, len: c_int) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if str.is_null() || start < 0 || len < 0 {
            return ptr::null_mut();
        }
        let str_len = unsafe { xmlStrlen(str) };
        if start >= str_len {
            return unsafe { xmlStrdup(b"\0" as *const u8 as *const xmlChar) };
        }
        let actual_len = if start + len > str_len {
            str_len - start
        } else {
            len
        };
        unsafe { xmlStrndup(str.add(start as usize), actual_len) }
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 6. Tree — Document, Node, Attribute, Namespace, DTD, Entity
// ═══════════════════════════════════════════════════════════════════════════════

/// Create a new document.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlNewDoc(const xmlChar *version);
/// ```
///
/// # SAFETY
///
/// - `version` must be a valid string or NULL (defaults to "1.0").
/// - Returns a newly allocated document. Caller must free with `xmlFreeDoc`.
#[no_mangle]
pub unsafe extern "C" fn xmlNewDoc(version: *const xmlChar) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::new_doc(version))
}

/// Free a document.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeDoc(xmlDocPtr doc);
/// ```
///
/// # SAFETY
///
/// - `doc` must be a valid document pointer or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlFreeDoc(doc: *mut _xmlDoc) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::tree::free_doc(doc);
    })
}

/// Get the compression mode of a document (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlGetDocCompressMode(const xmlDoc *doc);
/// ```
///
/// Returns the compression level (0-9) or -1 if `doc` is NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlGetDocCompressMode(doc: *mut _xmlDoc) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::xmlGetDocCompressMode(doc))
}

/// Set the compression mode of a document (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlSetDocCompressMode(xmlDocPtr doc, int mode);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSetDocCompressMode(doc: *mut _xmlDoc, mode: c_int) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::tree::xmlSetDocCompressMode(doc, mode);
    })
}

/// Create a new node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlNewNode(xmlNsPtr ns, const xmlChar *name);
/// ```
///
/// # SAFETY
///
/// - `ns` may be NULL.
/// - `name` must be a valid string.
/// - Returns a newly allocated node. Caller must free with `xmlFreeNode`.
#[no_mangle]
pub unsafe extern "C" fn xmlNewNode(ns: *mut _xmlNs, name: *const xmlChar) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::new_node(ns, name))
}

/// Free a node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeNode(xmlNodePtr node);
/// ```
///
/// # SAFETY
///
/// - `node` must be a valid node pointer or NULL.
/// - The node must NOT be part of a document tree (must be unlinked first).
#[no_mangle]
pub unsafe extern "C" fn xmlFreeNode(node: *mut _xmlNode) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::tree::free_node(node);
    })
}

/// Free a linked list of nodes (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeNodeList(xmlNodePtr node);
/// ```
///
/// Frees the node and all its siblings (following `next` pointers),
/// recursively freeing children. Matches upstream `xmlFreeNodeList`
/// (tree.c): a NULL argument is a no-op.
///
/// # SAFETY
///
/// - `node` must be a valid node pointer or NULL.
/// - The list must NOT be part of a document tree (must be unlinked first).
#[no_mangle]
pub unsafe extern "C" fn xmlFreeNodeList(node: *mut _xmlNode) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::tree::free_node_list(node);
    })
}

/// Unlink a node from its tree.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlUnlinkNode(xmlNodePtr node);
/// ```
///
/// # SAFETY
///
/// - `node` must be a valid node pointer or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlUnlinkNode(node: *mut _xmlNode) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::tree::unlink_node(node);
    })
}

/// Initialize a SAX handler with the default SAX2 callbacks (upstream SAX2.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlSAX2InitDefaultSAXHandler(xmlSAXHandler *hdlr, int warning);
/// ```
///
/// The `warning` parameter controls whether the warning callback is set in
/// upstream; the candidate always sets it (the parser dispatches warnings
/// identically) — a documented safe divergence tracked in the parity ledger.
///
/// # SAFETY
///
/// - `handler` must be a valid writable `_xmlSAXHandler` or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2InitDefaultSAXHandler(
    handler: *mut crate::libxml2::abi::structs::_xmlSAXHandler,
    _warning: c_int,
) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::dispatch::xmlSAX2InitDefaultSAXHandler(handler);
    })
}

/// Initialize a SAX handler with the default HTML callbacks (upstream SAX2.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlSAX2InitHtmlDefaultSAXHandler(xmlSAXHandler *hdlr);
/// ```
///
/// Upstream (SAX2.c `xmlSAX2InitHtmlDefaultSAXHandler`) fills the handler
/// with the SAX2 defaults minus the DTD-declaration callbacks
/// (resolveEntity/getParameterEntity/entityDecl/attributeDecl/elementDecl/
/// notationDecl/unparsedEntityDecl/reference/externalSubset are NULL) and
/// sets `initialized = 1` (not XML_SAX2_MAGIC). The candidate mirrors that
/// exactly.
///
/// # SAFETY
///
/// - `handler` must be a valid writable `_xmlSAXHandler` or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2InitHtmlDefaultSAXHandler(
    handler: *mut crate::libxml2::abi::structs::_xmlSAXHandler,
) {
    crate::libxml2::c_heap(|| {
        if handler.is_null() {
            return;
        }
        // SAFETY: handler is non-NULL and writable.
        unsafe {
            // The DTD-ish callbacks are not part of the HTML default set.
            if (*handler).initialized != 0 {
                return;
            }
            crate::libxml2::xml::sax::dispatch::xmlSAX2InitDefaultSAXHandler(handler);
            let h = &mut *handler;
            h.resolveEntity = None;
            h.getParameterEntity = None;
            h.entityDecl = None;
            h.attributeDecl = None;
            h.elementDecl = None;
            h.notationDecl = None;
            h.unparsedEntityDecl = None;
            h.reference = None;
            h.externalSubset = None;
            h.initialized = 1;
        }
    })
}

/// Add a child node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlAddChild(xmlNodePtr parent, xmlNodePtr cur);
/// ```
///
/// # SAFETY
///
/// - `parent` must be a valid node.
/// - `cur` must be a valid node (ownership transfers to parent).
/// - Returns pointer to the added child (borrowed).
#[no_mangle]
pub unsafe extern "C" fn xmlAddChild(parent: *mut _xmlNode, cur: *mut _xmlNode) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::add_child(parent, cur))
}

/// Add a sibling node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlAddSibling(xmlNodePtr cur, xmlNodePtr sibling);
/// ```
///
/// # SAFETY
///
/// Same as xmlAddChild, but adds after `cur` instead of as a child.
#[no_mangle]
pub unsafe extern "C" fn xmlAddSibling(
    cur: *mut _xmlNode,
    sibling: *mut _xmlNode,
) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::add_sibling(cur, sibling))
}

/// Create a new child element.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlNewChild(xmlNodePtr parent, xmlNsPtr ns,
///                        const xmlChar *name, const xmlChar *content);
/// ```
///
/// Creates a new element node, adds it as a child of `parent`, and
/// sets its content if `content` is non-NULL.
///
/// # SAFETY
///
/// - `parent` must be a valid node (may be NULL).
/// - `ns` may be NULL.
/// - `name` must be a valid string.
/// - Returns a newly allocated node (owned by parent).
#[no_mangle]
pub unsafe extern "C" fn xmlNewChild(
    parent: *mut _xmlNode,
    ns: *mut _xmlNs,
    name: *const xmlChar,
    content: *const xmlChar,
) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| {
        // UPSTREAM-PARITY (tree.c 2.15 xmlNewChild -> xmlNewDocNode -> xmlNewElem):
        // the content is parsed as an ATTRIBUTE VALUE (xmlNodeParseAttValue) —
        // character references are decoded (`a &#38; b` becomes `a & b`),
        // declared general entities become entity-ref children, and an EMPTY
        // content adds NO text child (SimpleXML addChild: bug44478 decode,
        // bug76712 `<bar/>` for addChild('bar','')). The old raw `new_text`
        // storage kept the reference text verbatim and appended an empty text
        // node for "".
        if parent.is_null() || name.is_null() {
            return ptr::null_mut();
        }
        let ptype = unsafe { (*parent).type_ };
        use crate::libxml2::abi::types::xmlElementType::*;
        if ptype != XML_DOCUMENT_NODE as c_int
            && ptype != XML_HTML_DOCUMENT_NODE as c_int
            && ptype != XML_DOCUMENT_FRAG_NODE as c_int
            && ptype != XML_ELEMENT_NODE as c_int
        {
            return ptr::null_mut();
        }
        let mut ns = ns;
        if ptype == XML_ELEMENT_NODE as c_int && ns.is_null() {
            ns = unsafe { (*parent).ns };
        }
        let node = crate::libxml2::abi::exports_tree::xmlNewDocNode(
            unsafe { (*parent).doc },
            ns,
            name,
            content,
        );
        if node.is_null() {
            return ptr::null_mut();
        }
        // Add the new element at the end of the parent's children (upstream
        // xmlNewChild links it directly after xmlNewDocNode).
        unsafe {
            (*node).parent = parent;
            if (*parent).children.is_null() {
                (*parent).children = node;
                (*parent).last = node;
            } else {
                let prev = (*parent).last;
                (*prev).next = node;
                (*node).prev = prev;
                (*parent).last = node;
            }
        }
        node
    })
}

/// Set the root element of a document.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlDocSetRootElement(xmlDocPtr doc, xmlNodePtr root);
/// ```
///
/// Returns the old root element (if any), which the caller must free.
///
/// # SAFETY
///
/// - `doc` must be a valid document.
/// - `root` must be a valid node (ownership transfers to doc).
#[no_mangle]
pub unsafe extern "C" fn xmlDocSetRootElement(
    doc: *mut _xmlDoc,
    root: *mut _xmlNode,
) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::doc_set_root_element(doc, root))
}

/// Get the root element of a document.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlDocGetRootElement(const xmlDoc *doc);
/// ```
///
/// Returns a borrowed pointer (do not free).
#[no_mangle]
pub extern "C" fn xmlDocGetRootElement(doc: *const _xmlDoc) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::doc_get_root_element(doc as *mut _xmlDoc))
}

/// Copy a node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlCopyNode(const xmlNodePtr node, int extended);
/// ```
///
/// If `extended` is 1, copies recursively (deep copy).
/// If `extended` is 0, copies only the node itself (shallow copy).
///
/// Returns a newly allocated copy. Caller must free with `xmlFreeNode`.
#[no_mangle]
pub unsafe extern "C" fn xmlCopyNode(node: *const _xmlNode, extended: c_int) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::copy_node(node, extended))
}

/// Copy a document.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlCopyDoc(const xmlDocPtr doc, int recursive);
/// ```
///
/// Returns a newly allocated copy. Caller must free with `xmlFreeDoc`.
#[no_mangle]
pub unsafe extern "C" fn xmlCopyDoc(doc: *const _xmlDoc, recursive: c_int) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::copy_doc(doc, recursive))
}

/// Create a text node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlNewText(const xmlChar *content);
/// ```
///
/// Creates a new text node with the given content.
/// If `content` is NULL, creates an empty text node.
#[no_mangle]
pub unsafe extern "C" fn xmlNewText(content: *const xmlChar) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::new_text(content))
}

/// Create a new comment node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlNewComment(const xmlChar *content);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlNewComment(content: *const xmlChar) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::new_comment(content))
}

/// Create a new PI node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlNewPI(const xmlChar *name, const xmlChar *content);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlNewPI(name: *const xmlChar, content: *const xmlChar) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::new_pi(name, content))
}

/// Create a new CDATA node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlNewCDataBlock(xmlDocPtr doc, const xmlChar *content, int len);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlNewCDataBlock(
    doc: *mut _xmlDoc,
    content: *const xmlChar,
    len: c_int,
) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::new_cdata_block(doc, content, len))
}

/// Create a new namespace definition.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNsPtr xmlNewNs(xmlNodePtr node, const xmlChar *href, const xmlChar *prefix);
/// ```
///
/// # SAFETY
///
/// - `node` may be NULL.
/// - `href` and `prefix` are copied.
/// - Returns a borrowed pointer (namespace is owned by the node).
#[no_mangle]
pub unsafe extern "C" fn xmlNewNs(
    node: *mut _xmlNode,
    href: *const xmlChar,
    prefix: *const xmlChar,
) -> *mut _xmlNs {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::new_ns(node, href, prefix))
}

/// Set the namespace of a node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlSetNs(xmlNodePtr node, xmlNsPtr ns);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSetNs(node: *mut _xmlNode, ns: *mut _xmlNs) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::tree::set_ns(node, ns);
    })
}

/// Get the namespace of a node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNsPtr xmlGetNsList(xmlDocPtr doc, const xmlNode *node);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetNsList(
    doc: *mut _xmlDoc,
    node: *const _xmlNode,
) -> *mut *mut _xmlNs {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::get_ns_list(doc, node as *mut _xmlNode))
}

/// Search for a namespace by href.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNsPtr xmlSearchNs(xmlDocPtr doc, xmlNodePtr node, const xmlChar *nameSpace);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSearchNs(
    doc: *mut _xmlDoc,
    node: *mut _xmlNode,
    nameSpace: *const xmlChar,
) -> *mut _xmlNs {
    // libxml2 2.9.14's xmlSearchNs, through the crate's port; the xml
    // prefix's declaration is found or made here.
    crate::libxml2::c_heap(|| {
        match unsafe { crate::libxml2::abi::port_bridge::search_ns(node, nameSpace) } {
            crate::libxml2::abi::port_bridge::NsSearch::Done(ns) => ns,
            crate::libxml2::abi::port_bridge::NsSearch::Xml => {
                crate::libxml2::xml::tree::search_ns(doc, node, nameSpace)
            }
        }
    })
}

/// Search for a namespace by href, using the full in-scope chain.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNsPtr xmlSearchNsByHref(xmlDocPtr doc, xmlNodePtr node, const xmlChar *href);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSearchNsByHref(
    doc: *mut _xmlDoc,
    node: *mut _xmlNode,
    href: *const xmlChar,
) -> *mut _xmlNs {
    // libxml2 2.9.14's xmlSearchNsByHref, through the crate's port; the XML
    // namespace's declaration is found or made here.
    crate::libxml2::c_heap(|| {
        match unsafe { crate::libxml2::abi::port_bridge::search_ns_by_href(node, href) } {
            crate::libxml2::abi::port_bridge::NsSearch::Done(ns) => ns,
            crate::libxml2::abi::port_bridge::NsSearch::Xml => {
                crate::libxml2::xml::tree::search_ns_by_href(doc, node, href)
            }
        }
    })
}

/// Set a property (attribute) on a node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlAttrPtr xmlSetProp(xmlNodePtr node, const xmlChar *name, const xmlChar *value);
/// ```
///
/// If the attribute already exists, its value is updated.
/// Returns a borrowed pointer to the attribute.
///
/// # SAFETY
///
/// - `node` must be a valid element node.
/// - `name` must be a valid string.
/// - `value` may be NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlSetProp(
    node: *mut _xmlNode,
    name: *const xmlChar,
    value: *const xmlChar,
) -> *mut _xmlAttr {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::set_prop(node, name, value))
}

/// Get a property value by name.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlGetProp(const xmlNode *node, const xmlChar *name);
/// ```
///
/// Returns a newly allocated string. Caller must free with `xmlFree`.
#[no_mangle]
pub unsafe extern "C" fn xmlGetProp(node: *const _xmlNode, name: *const xmlChar) -> *mut xmlChar {
    // libxml2 2.9.14's xmlGetProp, through the crate's port.
    crate::libxml2::c_heap(|| unsafe { crate::libxml2::abi::port_bridge::get_prop(node, name) })
}

/// Get a namespaced property value.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlGetNsProp(const xmlNode *node, const xmlChar *name, const xmlChar *nameSpace);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetNsProp(
    node: *const _xmlNode,
    name: *const xmlChar,
    nameSpace: *const xmlChar,
) -> *mut xmlChar {
    // libxml2 2.9.14's xmlGetNsProp, through the crate's port.
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::abi::port_bridge::get_ns_prop(node, name, nameSpace)
    })
}

/// Set a namespaced property.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlAttrPtr xmlSetNsProp(xmlNodePtr node, xmlNsPtr ns,
///                         const xmlChar *name, const xmlChar *value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSetNsProp(
    node: *mut _xmlNode,
    ns: *mut _xmlNs,
    name: *const xmlChar,
    value: *const xmlChar,
) -> *mut _xmlAttr {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::set_ns_prop(node, ns, name, value))
}

/// Remove a property by name.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlRemoveProp(xmlAttrPtr attr);
/// ```
///
/// Returns 0 on success, -1 on error.
#[no_mangle]
pub unsafe extern "C" fn xmlRemoveProp(attr: *mut _xmlAttr) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::remove_prop(attr))
}

/// Check whether a node has a property (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlAttrPtr xmlHasProp(const xmlNode *node, const xmlChar *name);
/// ```
///
/// Returns the attribute pointer or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlHasProp(node: *const _xmlNode, name: *const xmlChar) -> *mut _xmlAttr {
    // libxml2 2.9.14's xmlHasProp, through the crate's port.
    crate::libxml2::c_heap(|| unsafe { crate::libxml2::abi::port_bridge::has_prop(node, name) })
}

/// Check whether a node has a namespaced property (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlAttrPtr xmlHasNsProp(const xmlNode *node, const xmlChar *name,
///                         const xmlChar *nameSpace);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlHasNsProp(
    node: *const _xmlNode,
    name: *const xmlChar,
    nameSpace: *const xmlChar,
) -> *mut _xmlAttr {
    // libxml2 2.9.14's xmlHasNsProp, through the crate's port.
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::abi::port_bridge::has_ns_prop(node, name, nameSpace)
    })
}

/// Remove a property by name (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlUnsetProp(xmlNodePtr node, const xmlChar *name);
/// ```
///
/// Returns 0 on success, -1 if not found.
#[no_mangle]
pub unsafe extern "C" fn xmlUnsetProp(node: *mut _xmlNode, name: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::unset_prop(node, name))
}

/// Remove a namespaced property by name (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlUnsetNsProp(xmlNodePtr node, const xmlChar *name,
///                    const xmlChar *nameSpace);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlUnsetNsProp(
    node: *mut _xmlNode,
    name: *const xmlChar,
    nameSpace: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::unset_ns_prop(node, name, nameSpace))
}

/// Return the first child element (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlFirstElementChild(xmlNodePtr parent);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFirstElementChild(parent: *mut _xmlNode) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::first_element_child(parent))
}

/// Return the last child element (upstream tree.h).
#[no_mangle]
pub unsafe extern "C" fn xmlLastElementChild(parent: *mut _xmlNode) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::last_element_child(parent))
}

/// Return the next element sibling (upstream tree.h).
#[no_mangle]
pub unsafe extern "C" fn xmlNextElementSibling(node: *mut _xmlNode) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::next_element_sibling(node))
}

/// Return the previous element sibling (upstream tree.h).
#[no_mangle]
pub unsafe extern "C" fn xmlPreviousElementSibling(node: *mut _xmlNode) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::previous_element_sibling(node))
}

/// Count the child elements (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// unsigned long xmlChildElementCount(xmlNodePtr parent);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlChildElementCount(parent: *mut _xmlNode) -> c_ulong {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::child_element_count(parent))
}

/// Concatenate text to a node (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlTextConcat(xmlNodePtr node, const xmlChar *content, int len);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlTextConcat(
    node: *mut _xmlNode,
    content: *const xmlChar,
    len: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::text_concat(node, content, len))
}

/// Merge two text nodes (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlTextMerge(xmlNodePtr first, xmlNodePtr second);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlTextMerge(
    first: *mut _xmlNode,
    second: *mut _xmlNode,
) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::text_merge(first, second))
}

/// Get a DTD from a document, creating one if needed.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDtdPtr xmlGetIntSubset(const xmlDoc *doc);
/// ```
#[no_mangle]
pub const extern "C" fn xmlGetIntSubset(doc: *const _xmlDoc) -> *mut _xmlDtd {
    crate::libxml2::xml::tree::get_int_subset(doc)
}

/// Create a new DTD.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDtdPtr xmlNewDtd(xmlDocPtr doc, const xmlChar *name,
///                     const xmlChar *ExternalID, const xmlChar *SystemID);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlNewDtd(
    doc: *mut _xmlDoc,
    name: *const xmlChar,
    ExternalID: *const xmlChar,
    SystemID: *const xmlChar,
) -> *mut _xmlDtd {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::new_dtd(doc, name, ExternalID, SystemID))
}

/// Create a new entity.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlEntityPtr xmlNewEntity(xmlDocPtr doc, const xmlChar *name, int type,
///                           const xmlChar *ExternalID, const xmlChar *SystemID,
///                           const xmlChar *content);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlNewEntity(
    doc: *mut _xmlDoc,
    name: *const xmlChar,
    type_: c_int,
    ExternalID: *const xmlChar,
    SystemID: *const xmlChar,
    content: *const xmlChar,
) -> *mut _xmlEntity {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::tree::new_entity(doc, name, type_, ExternalID, SystemID, content)
    })
}

/// Get an entity by name.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlEntityPtr xmlGetDocEntity(const xmlDoc *doc, const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetDocEntity(
    doc: *const _xmlDoc,
    name: *const xmlChar,
) -> *mut _xmlEntity {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::get_doc_entity(doc, name))
}

/// Get a parameter entity by name.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlEntityPtr xmlGetParameterEntity(const xmlDoc *doc, const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetParameterEntity(
    doc: *const _xmlDoc,
    name: *const xmlChar,
) -> *mut _xmlEntity {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::get_parameter_entity(doc, name))
}

// ── DTD Declaration Exports ────────────────────────────────────────────

/// Create an internal subset (DTD).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDtdPtr xmlCreateIntSubset(xmlDocPtr doc, const xmlChar *name,
///                              const xmlChar *ExternalID, const xmlChar *SystemID);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCreateIntSubset(
    doc: *mut _xmlDoc,
    name: *const xmlChar,
    ExternalID: *const xmlChar,
    SystemID: *const xmlChar,
) -> *mut _xmlDtd {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::dtd::create_int_subset(doc, name, ExternalID, SystemID)
    })
}

/// Free a DTD.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeDtd(xmlDtdPtr dtd);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeDtd(dtd: *mut _xmlDtd) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::dtd::free_dtd(dtd);
    })
}

/// Add a notation declaration (upstream valid.h 2.15: the `ctxt` first
/// argument is part of the ABI; R-000176).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNotationPtr xmlAddNotationDecl(xmlValidCtxt *ctxt, xmlDtd *dtd,
///                                   const xmlChar *name,
///                                   const xmlChar *publicId,
///                                   const xmlChar *systemId);
/// ```
///
/// `ctxt` is accepted for ABI parity; upstream uses it only for validation
/// error reporting, which the candidate performs in `xml/validation` (the
/// parser-side error model), so the argument is currently unused.
#[no_mangle]
pub unsafe extern "C" fn xmlAddNotationDecl(
    _ctxt: *mut _xmlValidCtxt,
    dtd: *mut _xmlDtd,
    name: *const xmlChar,
    PublicID: *const xmlChar,
    SystemID: *const xmlChar,
) -> *mut _xmlNotation {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::dtd::add_notation_decl(dtd, name, PublicID, SystemID)
    })
}

/// Look up a notation declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNotationPtr xmlGetNotationDecl(xmlDtdPtr dtd, const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetNotationDecl(
    dtd: *mut _xmlDtd,
    name: *const xmlChar,
) -> *mut _xmlNotation {
    crate::libxml2::c_heap(|| crate::libxml2::xml::dtd::get_notation_decl(dtd, name))
}

/// Copy a notation declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNotationPtr xmlCopyNotation(xmlNotationPtr notation);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCopyNotation(notation: *mut _xmlNotation) -> *mut _xmlNotation {
    crate::libxml2::c_heap(|| crate::libxml2::xml::dtd::copy_notation(notation))
}

/// Free a notation declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeNotation(xmlNotationPtr notation);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeNotation(notation: *mut _xmlNotation) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::dtd::free_notation(notation);
    })
}

/// Add an element declaration (upstream valid.h 2.15: `ctxt` first arg;
/// R-000176).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlElementPtr xmlAddElementDecl(xmlValidCtxt *ctxt, xmlDtd *dtd,
///                                 const xmlChar *name, xmlElementTypeVal type,
///                                 xmlElementContent *content);
/// ```
///
/// `ctxt` is accepted for ABI parity; upstream uses it only for validation
/// error reporting (candidate: parser-side error model in `xml/validation`).
#[no_mangle]
pub unsafe extern "C" fn xmlAddElementDecl(
    _ctxt: *mut _xmlValidCtxt,
    dtd: *mut _xmlDtd,
    name: *const xmlChar,
    type_: c_int,
    content: *mut _xmlElementContent,
) -> *mut _xmlElement {
    crate::libxml2::c_heap(|| crate::libxml2::xml::dtd::add_element_decl(dtd, name, type_, content))
}

/// Look up an element declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlElementPtr xmlGetElementDecl(xmlDtdPtr dtd, const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetElementDecl(
    dtd: *mut _xmlDtd,
    name: *const xmlChar,
) -> *mut _xmlElement {
    crate::libxml2::c_heap(|| crate::libxml2::xml::dtd::get_element_decl(dtd, name))
}

/// Copy an element declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlElementPtr xmlCopyElement(xmlElementPtr elem);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCopyElement(elem: *mut _xmlElement) -> *mut _xmlElement {
    crate::libxml2::c_heap(|| crate::libxml2::xml::dtd::copy_element(elem))
}

/// Free an element declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeElement(xmlElementPtr elem);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeElement(elem: *mut _xmlElement) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::dtd::free_element(elem);
    })
}

/// Add an attribute declaration (upstream valid.h 2.15: 9-arg contract with
/// `ctxt` and the namespace key; R-000176).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlAttributePtr xmlAddAttributeDecl(xmlValidCtxt *ctxt, xmlDtd *dtd,
///                                     const xmlChar *elem, const xmlChar *name,
///                                     const xmlChar *ns, xmlAttributeType type,
///                                     xmlAttributeDefault def,
///                                     const xmlChar *defaultValue,
///                                     xmlEnumeration *tree);
/// ```
///
/// `ctxt` is accepted for ABI parity; upstream uses it only for validation
/// error reporting (candidate: parser-side error model in `xml/validation`).
/// The `ns` namespace is threaded into the DTD attribute table as the
/// middle hash key and into `attr->prefix`, exactly as upstream valid.c.
#[no_mangle]
pub unsafe extern "C" fn xmlAddAttributeDecl(
    _ctxt: *mut _xmlValidCtxt,
    dtd: *mut _xmlDtd,
    elem: *mut _xmlElement,
    name: *const xmlChar,
    ns: *const xmlChar,
    type_: c_int,
    def: c_int,
    defaultValue: *const xmlChar,
    tree: *mut _xmlEnumeration,
) -> *mut _xmlAttribute {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::dtd::add_attribute_decl(
            dtd,
            elem,
            name,
            ns,
            type_,
            def,
            defaultValue,
            tree,
        )
    })
}

/// Look up an attribute declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlAttributePtr xmlGetAttributeDecl(xmlDtdPtr dtd, xmlElementPtr elem,
///                                     const xmlChar *name, int namePrefix);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetAttributeDecl(
    dtd: *mut _xmlDtd,
    elem: *mut _xmlElement,
    name: *const xmlChar,
    namePrefix: c_int,
) -> *mut _xmlAttribute {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::dtd::get_attribute_decl(dtd, elem, name, namePrefix)
    })
}

/// Copy an attribute declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlAttributePtr xmlCopyAttribute(xmlAttributePtr attr);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCopyAttribute(attr: *mut _xmlAttribute) -> *mut _xmlAttribute {
    crate::libxml2::c_heap(|| crate::libxml2::xml::dtd::copy_attribute_decl(attr))
}

/// Free an attribute declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeAttribute(xmlAttributePtr attr);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeAttribute(attr: *mut _xmlAttribute) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::dtd::free_attribute(attr);
    })
}

/// Create a new element content model.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlElementContentPtr xmlNewElementContent(const xmlChar *name, int type);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlNewElementContent(
    name: *const xmlChar,
    type_: c_int,
) -> *mut _xmlElementContent {
    crate::libxml2::c_heap(|| crate::libxml2::xml::dtd::create_content_model(name, type_))
}

/// Copy an element content model.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlElementContentPtr xmlCopyElementContent(xmlElementContentPtr content);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCopyElementContent(
    content: *mut _xmlElementContent,
) -> *mut _xmlElementContent {
    crate::libxml2::c_heap(|| crate::libxml2::xml::dtd::copy_content_model(content))
}

/// Free an element content model.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeElementContent(xmlElementContentPtr cur);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeElementContent(cur: *mut _xmlElementContent) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::dtd::free_content_model(cur);
    })
}

// ── Entity Exports ─────────────────────────────────────────────────────

/// Add an entity declaration to a document's DTD (upstream entities.h 2.15:
/// entities.c `xmlAddEntity` — a full int/error-code contract, R-000176).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlAddEntity(xmlDoc *doc, int extSubset, const xmlChar *name, int type,
///                  const xmlChar *publicId, const xmlChar *systemId,
///                  const xmlChar *content, xmlEntity **out);
/// ```
///
/// Returns 0 on success (with the new entity in `*out`), `XML_ERR_ARGUMENT`
/// for NULL doc/name or an unknown type, `XML_DTD_NO_DTD` when the selected
/// subset does not exist, `XML_ERR_REDECL_PREDEF_ENTITY` for an invalid
/// predefined-entity redeclaration, `XML_ERR_NO_MEMORY` on allocation
/// failure and `XML_WAR_ENTITY_REDEFINED` when the name already exists.
/// `*out` is set to NULL on entry and on every failure.
#[no_mangle]
pub unsafe extern "C" fn xmlAddEntity(
    doc: *mut _xmlDoc,
    extSubset: c_int,
    name: *const xmlChar,
    type_: c_int,
    publicId: *const xmlChar,
    systemId: *const xmlChar,
    content: *const xmlChar,
    out: *mut *mut _xmlEntity,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::entities::add_entity_doc(
            doc, extSubset, name, type_, publicId, systemId, content, out,
        )
    })
}

/// Add an entity declaration to a document's internal subset (upstream
/// entities.c `xmlAddDocEntity`): if the document has no internal subset
/// one is created.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlEntityPtr xmlAddDocEntity(xmlDocPtr doc, const xmlChar *name, int type,
///                              const xmlChar *ExternalID, const xmlChar *SystemID,
///                              const xmlChar *content);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlAddDocEntity(
    doc: *mut _xmlDoc,
    name: *const xmlChar,
    type_: c_int,
    ExternalID: *const xmlChar,
    SystemID: *const xmlChar,
    content: *const xmlChar,
) -> *mut _xmlEntity {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::tree::add_doc_entity(doc, name, type_, ExternalID, SystemID, content)
    })
}

/// Add an entity declaration to a document's external subset (upstream
/// entities.c `xmlAddDtdEntity`).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlEntityPtr xmlAddDtdEntity(xmlDocPtr doc, const xmlChar *name, int type,
///                              const xmlChar *ExternalID, const xmlChar *SystemID,
///                              const xmlChar *content);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlAddDtdEntity(
    doc: *mut _xmlDoc,
    name: *const xmlChar,
    type_: c_int,
    ExternalID: *const xmlChar,
    SystemID: *const xmlChar,
    content: *const xmlChar,
) -> *mut _xmlEntity {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::tree::add_dtd_entity(doc, name, type_, ExternalID, SystemID, content)
    })
}

/// Get an entity declaration from a DTD (upstream entities.c
/// `xmlGetDtdEntity`): searches the internal then external subset.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlEntityPtr xmlGetDtdEntity(xmlDocPtr doc, const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetDtdEntity(
    doc: *mut _xmlDoc,
    name: *const xmlChar,
) -> *mut _xmlEntity {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::get_dtd_entity(doc, name))
}

/// Get an entity by name.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlEntityPtr xmlGetEntity(xmlDocPtr doc, const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetEntity(doc: *mut _xmlDoc, name: *const xmlChar) -> *mut _xmlEntity {
    crate::libxml2::c_heap(|| crate::libxml2::xml::entities::get_entity(doc, name))
}

/// Copy an entity.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlEntityPtr xmlCopyEntity(xmlEntityPtr entity);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCopyEntity(entity: *mut _xmlEntity) -> *mut _xmlEntity {
    crate::libxml2::c_heap(|| crate::libxml2::xml::entities::copy_entity(entity))
}

/// Free an entity.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeEntity(xmlEntityPtr entity);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeEntity(entity: *mut _xmlEntity) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::entities::free_entity(entity);
    })
}

/// Encode entities for reentrant output.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlEncodeEntitiesReentrant(xmlDocPtr doc, const xmlChar *input);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlEncodeEntitiesReentrant(
    doc: *mut _xmlDoc,
    input: *const xmlChar,
) -> *mut xmlChar {
    // libxml2 2.9.14's xmlEncodeEntitiesReentrant, through the crate's port.
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::abi::port_bridge::encode_entities_reentrant(doc, input)
    })
}

/// Encode special characters in a string (upstream entities.c
/// `xmlEncodeSpecialChars`): escapes `<`, `>`, `&`, `"` and `\r`.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlEncodeSpecialChars(const xmlDoc *doc, const xmlChar *input);
/// ```
///
/// Returns a newly allocated string (free with `xmlFree`) or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlEncodeSpecialChars(
    _doc: *const _xmlDoc,
    input: *const xmlChar,
) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if input.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            let len = crate::libxml2::xml::string::xml_strlen(input);
            // Worst case: every byte becomes a 6-byte entity (&#13; is 5; &quot;
            // is 6).
            let cap = len * 6 + 1;
            let out = crate::libxml2::abi::allocator::xmlMallocImpl(cap) as *mut xmlChar;
            if out.is_null() {
                return ptr::null_mut();
            }
            let mut o = 0usize;
            let mut i = 0usize;
            while i < len {
                let c = *input.add(i);
                let rep: &[u8] = match c {
                    b'<' => b"&lt;",
                    b'>' => b"&gt;",
                    b'&' => b"&amp;",
                    b'"' => b"&quot;",
                    b'\r' => b"&#13;",
                    _ => {
                        *out.add(o) = c;
                        o += 1;
                        i += 1;
                        continue;
                    }
                };
                core::ptr::copy_nonoverlapping(rep.as_ptr(), out.add(o), rep.len());
                o += rep.len();
                i += 1;
            }
            *out.add(o) = 0;
            out
        }
    })
}

/// Deprecated entity encoder (upstream 2.15 `xmlEncodeEntities`): the
/// symbol still exists for ABI compatibility but emits a one-time
/// deprecation warning and returns NULL (verified against the oracle DSO
/// disassembly — the 2.15 implementation returns NULL after warning).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlEncodeEntities(xmlDocPtr doc, const xmlChar *input);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlEncodeEntities(
    _doc: *mut _xmlDoc,
    _input: *const xmlChar,
) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        use core::sync::atomic::{AtomicBool, Ordering};
        static WARNED: AtomicBool = AtomicBool::new(false);
        if !WARNED.swap(true, Ordering::Relaxed) {
            // Match the oracle: one-time "deprecated" diagnostic on stderr.
            let msg = b"xmlEncodeEntities is deprecated, use xmlEncodeSpecialChars or xmlEncodeEntitiesReentrant\n";
            unsafe {
                libc::fwrite(
                    msg.as_ptr() as *const c_void,
                    1,
                    msg.len(),
                    libc::fdopen(2, b"w\0" as *const u8 as *const c_char),
                );
            }
        }
        ptr::null_mut()
    })
}

/// Get the line number of a node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// long xmlGetLineNo(const xmlNode *node);
/// ```
#[no_mangle]
pub extern "C" fn xmlGetLineNo(node: *const _xmlNode) -> c_long {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::get_line_no(node))
}

// ═══════════════════════════════════════════════════════════════════════════════
// Serialization — xmlNodeDump, xmlDocDump, xmlSaveFile, etc.
// ═══════════════════════════════════════════════════════════════════════════════

/// Dump a node to a buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlNodeDump(xmlBufferPtr buf, xmlDocPtr doc, xmlNodePtr cur, int level, int format);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlNodeDump(
    buf: *mut _xmlBuffer,
    doc: *mut _xmlDoc,
    cur: *mut _xmlNode,
    level: c_int,
    format: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if buf.is_null() || cur.is_null() {
            return -1;
        }
        crate::libxml2::xml::tree::xmlNodeDump(buf, doc, cur, level, format)
    })
}

/// Dump a document to a file pointer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlDocDump(FILE *f, xmlDocPtr doc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlDocDump(fp: *mut c_void, doc: *mut _xmlDoc) -> c_int {
    crate::libxml2::c_heap(|| {
        if fp.is_null() || doc.is_null() {
            return -1;
        }
        crate::libxml2::xml::tree::xmlDocDump(fp, doc)
    })
}

/// Dump a document to memory with format.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlDocDumpFormatMemory(xmlDocPtr doc, xmlChar **mem, int *size, int format);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlDocDumpFormatMemory(
    doc: *mut _xmlDoc,
    mem: *mut *mut xmlChar,
    size: *mut c_int,
    format: c_int,
) {
    crate::libxml2::c_heap(|| {
        if doc.is_null() || mem.is_null() {
            return;
        }
        crate::libxml2::xml::tree::xmlDocDumpFormatMemory(doc, mem, size, format)
    })
}

/// Dump a document to memory (unformatted).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlDocDumpMemory(xmlDocPtr doc, xmlChar **mem, int *size);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlDocDumpMemory(
    doc: *mut _xmlDoc,
    mem: *mut *mut xmlChar,
    size: *mut c_int,
) {
    crate::libxml2::c_heap(|| {
        if doc.is_null() || mem.is_null() {
            return;
        }
        crate::libxml2::xml::tree::xmlDocDumpMemory(doc, mem, size)
    })
}

/// Save a document to a file.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlSaveFile(const char *filename, xmlDocPtr cur);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSaveFile(filename: *const c_char, cur: *mut _xmlDoc) -> c_int {
    crate::libxml2::c_heap(|| {
        if filename.is_null() || cur.is_null() {
            return -1;
        }
        crate::libxml2::xml::tree::xmlSaveFile(filename, cur)
    })
}

/// Save a document to a file with encoding.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlSaveFileEnc(const char *filename, xmlDocPtr cur, const char *encoding);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSaveFileEnc(
    filename: *const c_char,
    cur: *mut _xmlDoc,
    encoding: *const c_char,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if filename.is_null() || cur.is_null() {
            return -1;
        }
        crate::libxml2::xml::tree::xmlSaveFileEnc(filename, cur, encoding)
    })
}

/// Save a document to a file with format.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlSaveFormatFile(const char *filename, xmlDocPtr cur, int format);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSaveFormatFile(
    filename: *const c_char,
    cur: *mut _xmlDoc,
    format: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if filename.is_null() || cur.is_null() {
            return -1;
        }
        crate::libxml2::xml::tree::xmlSaveFormatFile(filename, cur, format)
    })
}

/// Save a document to a file with encoding and format.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlSaveFormatFileEnc(const char *filename, xmlDocPtr cur, const char *encoding, int format);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSaveFormatFileEnc(
    filename: *const c_char,
    cur: *mut _xmlDoc,
    encoding: *const c_char,
    format: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if filename.is_null() || cur.is_null() {
            return -1;
        }
        crate::libxml2::xml::tree::xmlSaveFormatFileEnc(filename, cur, encoding, format)
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 7. Parser — SAX, DOM, Push, Reader
// ═══════════════════════════════════════════════════════════════════════════════

/// Read an XML document from a string.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlReadDoc(const xmlChar *cur, const char *URL,
///                      const char *encoding, int options);
/// ```
///
/// Returns a parsed document. Caller must free with `xmlFreeDoc`.
#[no_mangle]
pub unsafe extern "C" fn xmlReadDoc(
    cur: *const xmlChar,
    URL: *const c_char,
    encoding: *const c_char,
    options: c_int,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: cur must be a valid null-terminated xmlChar string if non-null.
        if cur.is_null() {
            return ptr::null_mut();
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        let len = crate::libxml2::xml::string::xml_strlen(cur);
        // §16.5.2: xmlReadDoc creates, parses and frees its own context inside
        // this call, so the input BORROWS the caller's string (zero copy); the
        // caller's buffer is only required to stay valid for the call.
        let input = crate::libxml2::xml::parser::helpers::input_from_memory_borrowed(
            cur as *const c_char,
            len as c_int,
        );
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        // UPSTREAM-PARITY (parser.c xmlReadDoc -> xmlCtxtReadDoc ->
        // xmlCtxtUseOptions): the deprecated read entry points derive the
        // historical struct members (keepBlanks, recovery, replaceEntities,
        // loadsubset, validate, pedantic, dictNames) from the option bits. Skipping
        // this left XML_PARSE_NOBLANKS inert for `xmllint --format/--noblanks` and
        // for every consumer of the deprecated read API.
        crate::libxml2::abi::exports_parser::apply_options(ctxt, options);
        if crate::libxml2::xml::parser::helpers::parse_document(ctxt) != 0 {
            let doc = (*ctxt).myDoc;
            crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
            return doc;
        }
        let doc = (*ctxt).myDoc;
        if !doc.is_null() {
            (*doc).URL = crate::libxml2::xml::string::xml_strdup(URL as *const xmlChar);
        }
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        doc
    })
}

/// Read an XML document from a file.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlReadFile(const char *URL, const char *encoding, int options);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlReadFile(
    URL: *const c_char,
    encoding: *const c_char,
    options: c_int,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: URL must be a valid C string or NULL.
        if URL.is_null() {
            return ptr::null_mut();
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        // UPSTREAM-PARITY (parser.c xmlReadFile -> xmlCtxtReadFile): options are
        // applied before the input open (xmlCtxtUseOptions -> xmlCtxtNewInputFromUrl
        // -> xmlLoadResource), so a registered external entity loader observes
        // them; below it the xmlParserInputBufferCreateFilenameDefault (php
        // streams loader) is consulted — a NULL result raises xmlCtxtErrIO — "I/O
        // warning : failed to load \"%s\": %s\n" — and the load fails.
        //
        // The historical struct members are derived from the option bits exactly
        // like upstream xmlCtxtSetOptionsInternal; deriving them by hand (only
        // replaceEntities used to be mirrored) silently dropped XML_PARSE_NOBLANKS.
        crate::libxml2::abi::exports_parser::apply_options(ctxt, options);
        let input = match crate::libxml2::abi::exports_parser::open_filename_routed(URL, ctxt) {
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Loaded(i) => i,
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Failed => {
                crate::libxml2::abi::exports_parser::emit_io_warning(
                    ctxt,
                    crate::libxml2::abi::exports_parser::io_load_failure_message(URL),
                );
                crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                return ptr::null_mut();
            }
            crate::libxml2::abi::exports_parser::RoutedFileOpen::EntityLoaderFailed => {
                crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                return ptr::null_mut();
            }
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Builtin => {
                match crate::libxml2::xml::parser::helpers::input_from_file(URL) {
                    Ok(input) => input,
                    Err(_) => {
                        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                        return ptr::null_mut();
                    }
                }
            }
        };
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        if crate::libxml2::xml::parser::helpers::parse_document(ctxt) != 0 {
            let doc = (*ctxt).myDoc;
            crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
            // UPSTREAM-PARITY: on a hard (non-recoverable) parse error the
            // partially built document is discarded and NULL is returned; with
            // XML_PARSE_RECOVER the partial tree is kept.
            if options & 1 << 0 != 0 {
                return doc;
            }
            if !doc.is_null() {
                crate::libxml2::xml::tree::free_doc(doc);
            }
            return ptr::null_mut();
        }
        let doc = (*ctxt).myDoc;
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        doc
    })
}

/// Recover-parse a document from a string (upstream parser.h): same as
/// `xmlReadDoc` with XML_PARSE_RECOVER forced.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlRecoverDoc(const xmlChar *cur);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlRecoverDoc(cur: *const xmlChar) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| unsafe { xmlReadDoc(cur, ptr::null(), ptr::null(), 1 << 0) })
}

/// Recover-parse a document from a file (upstream parser.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlRecoverFile(const char *filename);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlRecoverFile(filename: *const c_char) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| unsafe { xmlReadFile(filename, ptr::null(), 1 << 0) })
}

/// Recover-parse a document from memory (upstream parser.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlRecoverMemory(const char *buffer, int size);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlRecoverMemory(buffer: *const c_char, size: c_int) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| unsafe {
        xmlReadMemory(buffer, size, ptr::null(), ptr::null(), 1 << 0)
    })
}

/// Read an XML document from a file (upstream parser.h).
/// Canonically record an explicit input `encoding` on `doc->encoding` when
/// the caller supplied one and the document has no encoding of its own.
///
/// Mirrors upstream: the encoding name is canonicalized via the encoding
/// handler table (so `utf-8`/`UTF8` become `UTF-8`, `latin1` becomes
/// `ISO-8859-1`, …) rather than stored verbatim.
///
/// # SAFETY
///
/// - `doc` must be a valid `_xmlDoc` with a NULL `encoding` field.
/// - `encoding` must be a valid NUL-terminated C string.
unsafe fn canonical_doc_encoding(doc: *mut _xmlDoc, encoding: *const c_char) {
    let handler = crate::libxml2::xml::encoding::xmlFindCharEncodingHandler(encoding);
    if handler.is_null() {
        return;
    }
    // SAFETY: handler is non-NULL; name is a NUL-terminated owned buffer.
    let name = unsafe { (*handler).name }; // *mut c_char
    if name.is_null() {
        return;
    }
    // SAFETY: name is a valid NUL-terminated string; caller frees via xmlFree.
    unsafe {
        (*doc).encoding = crate::libxml2::xml::string::xml_strdup(name as *const xmlChar);
    }
}

/// Parse an XML document from a C memory buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlReadMemory(const char *buffer, int size,
///                         const char *URL, const char *encoding, int options);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlReadMemory(
    buffer: *const c_char,
    size: c_int,
    URL: *const c_char,
    encoding: *const c_char,
    options: c_int,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: buffer must be a valid pointer with at least `size` readable
        // bytes. An empty input (size 0) is still parsed — upstream reports
        // "Document is empty".
        if buffer.is_null() || size < 0 {
            return ptr::null_mut();
        }
        // UPSTREAM-PARITY + HOSTILE-ABI hardening (parser.c 2.15 xmlReadMemory):
        // upstream only rejects `size < 0` and then streams from the caller's
        // buffer, so a size at or beyond INT_MAX turns into an unsized wild read
        // (the oracle's own outcome for xmlReadMemory("<a/>", INT_MAX, ...) is a
        // NULL document — or a crash of the oracle itself depending on the heap
        // layout). The candidate rejects such sizes up front instead of copying
        // ~2 GiB from the caller's buffer; the observable result matches the
        // oracle's deterministic probe outcome (HOSTILE-ABI D1).
        if size == c_int::MAX {
            return ptr::null_mut();
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        // UPSTREAM-PARITY: the URL becomes the input's filename (feeds the
        // `file:line:` error prefix and doc->URL). §16.5.2: xmlReadMemory owns
        // its context for the duration of this call, so the input BORROWS the
        // caller's buffer — zero copies on the ordinary UTF-8 path (the caller's
        // memory only has to stay valid for the call, exactly like upstream's
        // xmlReadMemory streaming contract). A caller-supplied `encoding` below
        // converts to an owned transcoded buffer when it applies.
        let mut input = crate::libxml2::xml::parser::helpers::input_from_memory_named_borrowed(
            buffer, size, URL,
        );
        // UPSTREAM-PARITY (xmlReadMemory -> xmlCtxtReadMemory): an explicit
        // `encoding` argument switches the input before parsing (lxml/KIND-2/4
        // python strings arrive as raw UTF-16/UCS-4). Best-effort: unknown
        // names leave the raw bytes for BOM/declaration detection.
        if !encoding.is_null() {
            let name = core::ffi::CStr::from_ptr(encoding).to_bytes();
            input.apply_explicit_input_encoding(name);
        }
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        // UPSTREAM-PARITY (xmlReadMemory -> xmlCtxtReadMemory): the parse
        // options are mirrored into the context members (dictNames, keepBlanks,
        // recovery, ...) before parsing starts.
        crate::libxml2::abi::exports_parser::apply_options(ctxt, options);
        let parsed = crate::libxml2::xml::parser::helpers::parse_document(ctxt);
        let doc = (*ctxt).myDoc;
        // UPSTREAM-PARITY: the URL is attached to the document on success AND on
        // the recovery path (the partial tree keeps the document identity).
        if !doc.is_null() && !URL.is_null() && (*doc).URL.is_null() {
            (*doc).URL = crate::libxml2::xml::string::xml_strdup(URL as *const xmlChar);
        }
        // UPSTREAM-PARITY (xmlCtxtReadMemory): an explicit `encoding` argument
        // is recorded on the document when the document carries no encoding
        // declaration of its own, so `doc->encoding` (nokogiri Document#encoding)
        // reflects what the caller requested.
        if !doc.is_null() && (*doc).encoding.is_null() && !encoding.is_null() {
            canonical_doc_encoding(doc, encoding);
        }
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        if parsed != 0 {
            // UPSTREAM-PARITY: on a hard (non-recoverable) parse error the
            // partially built document is discarded and NULL is returned; with
            // XML_PARSE_RECOVER the partial tree is kept.
            if options & 1 << 0 != 0 {
                return doc;
            }
            if !doc.is_null() {
                crate::libxml2::xml::tree::free_doc(doc);
            }
            return ptr::null_mut();
        }
        doc
    })
}

/// Load a list of catalogs (upstream `xmlLoadCatalogs`).
///
/// # SAFETY
///
/// - `catalogs` must be a valid NUL-terminated string or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlLoadCatalogs(catalogs: *const c_char) {
    crate::libxml2::c_heap(|| {
        if !catalogs.is_null() {
            crate::libxml2::xml::catalog::load_catalog(catalogs);
        }
    })
}

/// Load a single catalog (upstream `xmlLoadCatalog`).
///
/// # SAFETY
///
/// - `catalogs` must be a valid NUL-terminated string or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlLoadCatalog(catalogs: *const c_char) -> c_int {
    crate::libxml2::c_heap(|| {
        // UPSTREAM-PARITY (catalog.c xmlLoadCatalog): returns 0 on success,
        // 1 on error (unlike xmlCatalogLoad which returns the catalog handle).
        let handle = crate::libxml2::xml::catalog::load_catalog(catalogs);
        if handle.is_null() {
            1
        } else {
            0
        }
    })
}

/// Read an XML document from a file descriptor.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlReadFd(int fd, const char *URL, const char *encoding, int options);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlReadFd(
    fd: c_int,
    URL: *const c_char,
    encoding: *const c_char,
    options: c_int,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: fd must be a valid open file descriptor.
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        // Read all data from the fd
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        loop {
            let n = libc::read(fd, tmp.as_mut_ptr() as *mut c_void, tmp.len());
            if n <= 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n as usize]);
        }
        let input = crate::libxml2::xml::parser::helpers::input_from_memory(
            buf.as_ptr() as *const c_char,
            buf.len() as c_int,
        );
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        // UPSTREAM-PARITY (parser.c xmlReadFd -> xmlCtxtReadFd -> xmlCtxtUseOptions):
        // derive the historical struct members from the option bits.
        crate::libxml2::abi::exports_parser::apply_options(ctxt, options);
        if crate::libxml2::xml::parser::helpers::parse_document(ctxt) != 0 {
            let doc = (*ctxt).myDoc;
            crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
            return doc;
        }
        let doc = (*ctxt).myDoc;
        if !doc.is_null() && !URL.is_null() {
            (*doc).URL = crate::libxml2::xml::string::xml_strdup(URL as *const xmlChar);
        }
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        doc
    })
}

/// Read an XML document from I/O callbacks.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlReadIO(xmlInputReadCallback ioread, xmlInputCloseCallback ioclose,
///                     void *ioctx, const char *URL, const char *encoding, int options);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlReadIO(
    ioread: Option<xmlInputReadCallback>,
    ioclose: Option<xmlInputCloseCallback>,
    ioctx: *mut c_void,
    URL: *const c_char,
    encoding: *const c_char,
    options: c_int,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: callbacks must be valid function pointers if non-NULL.
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        let input = crate::libxml2::xml::parser::helpers::input_from_io(ioread, ioclose, ioctx);
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        // UPSTREAM-PARITY (parser.c xmlReadIO -> xmlCtxtReadIO -> xmlCtxtUseOptions):
        // derive the historical struct members from the option bits.
        crate::libxml2::abi::exports_parser::apply_options(ctxt, options);
        let parsed = crate::libxml2::xml::parser::helpers::parse_document(ctxt);
        let doc = (*ctxt).myDoc;
        // UPSTREAM-PARITY (xmlReadIO -> xmlCtxtReadIO): the URL is attached to the
        // document on success AND on the recovery path (the partial tree keeps the
        // document identity).
        if !doc.is_null() && !URL.is_null() && (*doc).URL.is_null() {
            (*doc).URL = crate::libxml2::xml::string::xml_strdup(URL as *const xmlChar);
        }
        if !doc.is_null() && (*doc).encoding.is_null() && !encoding.is_null() {
            canonical_doc_encoding(doc, encoding);
        }
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        if parsed != 0 {
            // UPSTREAM-PARITY: on a hard (non-recoverable) parse error the
            // partially built document is discarded and NULL is returned; only with
            // XML_PARSE_RECOVER is the partial tree kept. nokogiri's read_io/strict
            // path relies on NULL here to raise a SyntaxError.
            if options & 1 << 0 != 0 {
                return doc;
            }
            if !doc.is_null() {
                crate::libxml2::xml::tree::free_doc(doc);
            }
            return ptr::null_mut();
        }
        doc
    })
}

/// Parse an XML document (SAX1).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlSAXParseDoc(xmlSAXHandlerPtr sax, const xmlChar *cur, int recovery);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSAXParseDoc(
    sax: *mut _xmlSAXHandler,
    cur: *const xmlChar,
    recovery: c_int,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: cur must be a valid null-terminated xmlChar string.
        if cur.is_null() {
            return ptr::null_mut();
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        if !sax.is_null() {
            (*ctxt).sax = sax;
            (*ctxt).userData = (*ctxt).sax as *mut c_void;
        }
        if recovery != 0 {
            (*ctxt).recovery = 1;
            (*ctxt).options |= 1; // XML_PARSE_RECOVER
        }
        let len = crate::libxml2::xml::string::xml_strlen(cur);
        // §16.5.2 zero-copy: xmlSAXParseDoc creates, parses and frees its own
        // context inside this call — the input borrows the caller's string.
        let input = crate::libxml2::xml::parser::helpers::input_from_memory_borrowed(
            cur as *const c_char,
            len as c_int,
        );
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        crate::libxml2::xml::parser::helpers::parse_document(ctxt);
        let doc = (*ctxt).myDoc;
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        doc
    })
}

/// Parse an XML document (SAX1) with user data (upstream parser.h
/// `xmlSAXParseDocWithData`): `user_data` is passed to the SAX callbacks.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlSAXParseDocWithData(xmlSAXHandlerPtr sax, const xmlChar *cur,
///                                  int recovery, void *data);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSAXParseDocWithData(
    sax: *mut _xmlSAXHandler,
    cur: *const xmlChar,
    recovery: c_int,
    data: *mut c_void,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: cur must be a valid null-terminated xmlChar string.
        if cur.is_null() {
            return ptr::null_mut();
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        if !sax.is_null() {
            (*ctxt).sax = sax;
        }
        (*ctxt).userData = data;
        if recovery != 0 {
            (*ctxt).recovery = 1;
            (*ctxt).options |= 1; // XML_PARSE_RECOVER
        }
        let len = crate::libxml2::xml::string::xml_strlen(cur);
        // §16.5.2 zero-copy: xmlSAXParseDocWithData owns its context for this
        // call — the input borrows the caller's string.
        let input = crate::libxml2::xml::parser::helpers::input_from_memory_borrowed(
            cur as *const c_char,
            len as c_int,
        );
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        crate::libxml2::xml::parser::helpers::parse_document(ctxt);
        let doc = (*ctxt).myDoc;
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        doc
    })
}
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlSAXParseFileWithData(xmlSAXHandlerPtr sax, const char *filename,
///                                   int recovery, void *data);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSAXParseFileWithData(
    sax: *mut _xmlSAXHandler,
    filename: *const c_char,
    recovery: c_int,
    data: *mut c_void,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: filename must be a valid C string or NULL.
        if filename.is_null() {
            return ptr::null_mut();
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        if !sax.is_null() {
            (*ctxt).sax = sax;
        }
        (*ctxt).userData = data;
        if recovery != 0 {
            (*ctxt).recovery = 1;
            (*ctxt).options |= 1; // XML_PARSE_RECOVER
        }
        let input = match crate::libxml2::abi::exports_parser::open_filename_routed(filename, ctxt)
        {
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Loaded(input) => input,
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Failed => {
                crate::libxml2::abi::exports_parser::emit_io_warning(
                    ctxt,
                    crate::libxml2::abi::exports_parser::io_load_failure_message(filename),
                );
                crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                return ptr::null_mut();
            }
            crate::libxml2::abi::exports_parser::RoutedFileOpen::EntityLoaderFailed => {
                crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                return ptr::null_mut();
            }
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Builtin => {
                match crate::libxml2::xml::parser::helpers::input_from_file(filename) {
                    Ok(input) => input,
                    Err(_) => {
                        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                        return ptr::null_mut();
                    }
                }
            }
        };
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        crate::libxml2::xml::parser::helpers::parse_document(ctxt);
        let doc = (*ctxt).myDoc;
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        doc
    })
}

/// Parse an XML document (SAX1) with user data from memory (upstream
/// parser.h `xmlSAXParseMemoryWithData`).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlSAXParseMemoryWithData(xmlSAXHandlerPtr sax, const char *buffer,
///                                     int size, int recovery, void *data);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSAXParseMemoryWithData(
    sax: *mut _xmlSAXHandler,
    buffer: *const c_char,
    size: c_int,
    recovery: c_int,
    data: *mut c_void,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: buffer must be a valid pointer with `size` readable bytes.
        if buffer.is_null() || size <= 0 {
            return ptr::null_mut();
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        if !sax.is_null() {
            (*ctxt).sax = sax;
        }
        (*ctxt).userData = data;
        if recovery != 0 {
            (*ctxt).recovery = 1;
            (*ctxt).options |= 1; // XML_PARSE_RECOVER
        }
        // §16.5.2 zero-copy: xmlSAXParseMemoryWithData owns its context for this
        // call — the input borrows the caller's buffer.
        let input = crate::libxml2::xml::parser::helpers::input_from_memory_borrowed(buffer, size);
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        crate::libxml2::xml::parser::helpers::parse_document(ctxt);
        let doc = (*ctxt).myDoc;
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        doc
    })
}

/// Parse an XML file (SAX1).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlSAXParseFile(xmlSAXHandlerPtr sax, const char *filename, int recovery);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSAXParseFile(
    sax: *mut _xmlSAXHandler,
    filename: *const c_char,
    recovery: c_int,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: filename must be a valid C string.
        if filename.is_null() {
            return ptr::null_mut();
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        if !sax.is_null() {
            (*ctxt).sax = sax;
            (*ctxt).userData = (*ctxt).sax as *mut c_void;
        }
        if recovery != 0 {
            (*ctxt).recovery = 1;
            (*ctxt).options |= 1;
        }
        let input = match crate::libxml2::abi::exports_parser::open_filename_routed(filename, ctxt)
        {
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Loaded(input) => input,
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Failed => {
                crate::libxml2::abi::exports_parser::emit_io_warning(
                    ctxt,
                    crate::libxml2::abi::exports_parser::io_load_failure_message(filename),
                );
                crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                return ptr::null_mut();
            }
            crate::libxml2::abi::exports_parser::RoutedFileOpen::EntityLoaderFailed => {
                crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                return ptr::null_mut();
            }
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Builtin => {
                match crate::libxml2::xml::parser::helpers::input_from_file(filename) {
                    Ok(input) => input,
                    Err(_) => {
                        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                        return ptr::null_mut();
                    }
                }
            }
        };
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        crate::libxml2::xml::parser::helpers::parse_document(ctxt);
        let doc = (*ctxt).myDoc;
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        doc
    })
}

/// Parse an XML document from memory (SAX1).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlSAXParseMemory(xmlSAXHandlerPtr sax,
///                             const char *buffer, int size, int recovery);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSAXParseMemory(
    sax: *mut _xmlSAXHandler,
    buffer: *const c_char,
    size: c_int,
    recovery: c_int,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: buffer must be valid with at least `size` bytes.
        if buffer.is_null() || size <= 0 {
            return ptr::null_mut();
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        if !sax.is_null() {
            (*ctxt).sax = sax;
            (*ctxt).userData = (*ctxt).sax as *mut c_void;
        }
        if recovery != 0 {
            (*ctxt).recovery = 1;
            (*ctxt).options |= 1;
        }
        // §16.5.2 zero-copy: xmlSAXParseMemory owns its context for this call —
        // the input borrows the caller's buffer.
        let input = crate::libxml2::xml::parser::helpers::input_from_memory_borrowed(buffer, size);
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        crate::libxml2::xml::parser::helpers::parse_document(ctxt);
        let doc = (*ctxt).myDoc;
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        doc
    })
}

/// SAX user parse file.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlSAXUserParseFile(xmlSAXHandlerPtr sax, void *user_data,
///                         const char *filename);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSAXUserParseFile(
    sax: *mut _xmlSAXHandler,
    user_data: *mut c_void,
    filename: *const c_char,
) -> c_int {
    crate::libxml2::c_heap(|| {
        // SAFETY: filename must be a valid C string. sax and user_data may be NULL.
        if filename.is_null() {
            return -1;
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return -1;
        }
        if !sax.is_null() {
            // UPSTREAM-PARITY (parser.c xmlSAXUserParseFile): same copy-into-
            //-own-storage contract as xmlSAXUserParseMemory (HOSTILE-CALLBACKS
            // C10 class).
            if unsafe { (*sax).initialized } == XML_SAX2_MAGIC as c_uint {
                unsafe {
                    ptr::copy_nonoverlapping(sax as *const _xmlSAXHandler, (*ctxt).sax, 1);
                }
            } else {
                unsafe {
                    ptr::copy_nonoverlapping(
                        sax as *const u8,
                        (*ctxt).sax as *mut u8,
                        size_of::<crate::libxml2::abi::structs::_xmlSAXHandlerV1>(),
                    );
                }
            }
        }
        (*ctxt).userData = if !user_data.is_null() {
            user_data
        } else {
            ctxt as *mut c_void
        };
        let input = match crate::libxml2::abi::exports_parser::open_filename_routed(filename, ctxt)
        {
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Loaded(input) => input,
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Failed => {
                crate::libxml2::abi::exports_parser::emit_io_warning(
                    ctxt,
                    crate::libxml2::abi::exports_parser::io_load_failure_message(filename),
                );
                crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                return -1;
            }
            crate::libxml2::abi::exports_parser::RoutedFileOpen::EntityLoaderFailed => {
                crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                return -1;
            }
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Builtin => {
                match crate::libxml2::xml::parser::helpers::input_from_file(filename) {
                    Ok(input) => input,
                    Err(_) => {
                        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                        return -1;
                    }
                }
            }
        };
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        let ret = crate::libxml2::xml::parser::helpers::parse_document(ctxt);
        // UPSTREAM-PARITY (parser.c xmlSAXUserParseFile): 0 when well-formed,
        // otherwise the recorded errNo (or -1).
        let ret = if ret == 0 {
            0
        } else {
            let err = unsafe { (*ctxt).errNo };
            if err != crate::libxml2::abi::types::XML_ERR_OK {
                err
            } else {
                -1
            }
        };
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        ret
    })
}

/// SAX user parse memory.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlSAXUserParseMemory(xmlSAXHandlerPtr sax, void *user_data,
///                           const char *buffer, int size);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSAXUserParseMemory(
    sax: *mut _xmlSAXHandler,
    user_data: *mut c_void,
    buffer: *const c_char,
    size: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| {
        // SAFETY: buffer must be valid with at least `size` bytes.
        if buffer.is_null() || size <= 0 {
            return -1;
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return -1;
        }
        if !sax.is_null() {
            // UPSTREAM-PARITY (parser.c xmlSAXUserParseMemory): the caller's
            // handler is COPIED into the context's own SAX struct — never
            // borrowed — so xmlFreeParserCtxt frees only the copy. SAX2-magic
            // handlers are copied in full; legacy handlers expose only the V1
            // prefix (HOSTILE-CALLBACKS C10: borrowing the caller's struct made
            // xmlFreeParserCtxt free a stack object).
            if unsafe { (*sax).initialized } == XML_SAX2_MAGIC as c_uint {
                unsafe {
                    ptr::copy_nonoverlapping(sax as *const _xmlSAXHandler, (*ctxt).sax, 1);
                }
            } else {
                unsafe {
                    ptr::copy_nonoverlapping(
                        sax as *const u8,
                        (*ctxt).sax as *mut u8,
                        size_of::<crate::libxml2::abi::structs::_xmlSAXHandlerV1>(),
                    );
                }
            }
        }
        (*ctxt).userData = if !user_data.is_null() {
            user_data
        } else {
            ctxt as *mut c_void
        };
        let input = crate::libxml2::xml::parser::helpers::input_from_memory(buffer, size);
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        let ret = crate::libxml2::xml::parser::helpers::parse_document(ctxt);
        // UPSTREAM-PARITY (parser.c xmlSAXUserParseMemory): the return value is
        // 0 when well-formed, otherwise the recorded errNo (or -1).
        let ret = if ret == 0 {
            0
        } else {
            let err = unsafe { (*ctxt).errNo };
            if err != crate::libxml2::abi::types::XML_ERR_OK {
                err
            } else {
                -1
            }
        };
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
        ret
    })
}

/// Parse an XML document from a string (DOM).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlParseDoc(const xmlChar *cur);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlParseDoc(cur: *const xmlChar) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: cur must be a valid null-terminated xmlChar string.
        if cur.is_null() {
            return ptr::null_mut();
        }
        xmlReadDoc(cur, ptr::null(), ptr::null(), 0)
    })
}

/// Parse an XML file (DOM).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlParseFile(const char *filename);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlParseFile(filename: *const c_char) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: filename must be a valid C string.
        if filename.is_null() {
            return ptr::null_mut();
        }
        xmlReadFile(filename, ptr::null(), 0)
    })
}

/// Parse an XML document from memory (DOM).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlParseMemory(const char *buffer, int size);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlParseMemory(buffer: *const c_char, size: c_int) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: buffer must be valid with at least `size` bytes.
        if buffer.is_null() || size <= 0 {
            return ptr::null_mut();
        }
        xmlReadMemory(buffer, size, ptr::null(), ptr::null(), 0)
    })
}

/// Create a file parser context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserCtxtPtr xmlCreateFileParserCtxt(const char *filename);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCreateFileParserCtxt(filename: *const c_char) -> *mut _xmlParserCtxt {
    crate::libxml2::c_heap(|| {
        // SAFETY: filename must be a valid C string.
        if filename.is_null() {
            return ptr::null_mut();
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        let input = match crate::libxml2::abi::exports_parser::open_filename_routed(filename, ctxt)
        {
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Loaded(input) => input,
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Failed => {
                // UPSTREAM-PARITY (parser.c xmlCreateFileParserCtxt ->
                // xmlNewInputFromFile): a failed open raises the xmlCtxtErrIO
                // warning through the context channel.
                crate::libxml2::abi::exports_parser::emit_io_warning(
                    ctxt,
                    crate::libxml2::abi::exports_parser::io_load_failure_message(filename),
                );
                crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                return ptr::null_mut();
            }
            crate::libxml2::abi::exports_parser::RoutedFileOpen::EntityLoaderFailed => {
                crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                return ptr::null_mut();
            }
            crate::libxml2::abi::exports_parser::RoutedFileOpen::Builtin => {
                match crate::libxml2::xml::parser::helpers::input_from_file(filename) {
                    Ok(input) => input,
                    Err(_) => {
                        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
                        return ptr::null_mut();
                    }
                }
            }
        };
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        ctxt
    })
}

/// Create a document parser context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserCtxtPtr xmlCreateDocParserCtxt(const xmlChar *cur);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCreateDocParserCtxt(cur: *const xmlChar) -> *mut _xmlParserCtxt {
    crate::libxml2::c_heap(|| {
        // SAFETY: cur must be a valid null-terminated xmlChar string.
        if cur.is_null() {
            return ptr::null_mut();
        }
        let ctxt = crate::libxml2::xml::parser::helpers::create_parser_ctxt();
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        let len = crate::libxml2::xml::string::xml_strlen(cur);
        let input = crate::libxml2::xml::parser::helpers::input_from_memory(
            cur as *const c_char,
            len as c_int,
        );
        crate::libxml2::xml::parser::helpers::setup_parser_input(ctxt, input);
        ctxt
    })
}

/// Parse a document using an existing parser context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlParseDocument(xmlParserCtxtPtr ctxt);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlParseDocument(ctxt: *mut _xmlParserCtxt) -> c_int {
    crate::libxml2::c_heap(|| {
        // SAFETY: ctxt must be a valid parser context.
        if ctxt.is_null() {
            return -1;
        }
        crate::libxml2::xml::parser::helpers::parse_document(ctxt)
    })
}

/// Free a parser context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeParserCtxt(xmlParserCtxtPtr ctxt);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeParserCtxt(ctxt: *mut _xmlParserCtxt) {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return;
        }
        crate::libxml2::xml::parser::helpers::free_parser_ctxt(ctxt);
    })
}

/// Set parser options.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCtxtUseOptions(xmlParserCtxtPtr ctxt, int options);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCtxtUseOptions(ctxt: *mut _xmlParserCtxt, options: c_int) -> c_int {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return -1;
        }
        // libxml2 2.9.14 (parser.c xmlCtxtUseOptionsInternal): the struct
        // members (recovery, replaceEntities, loadsubset, validate, pedantic,
        // keepBlanks, dictNames) follow this call's `options`, while
        // ctxt->options only ever gains bits (NOWARNING and NOERROR clear SAX
        // channels instead, in apply_options). PHP's expat compat layer
        // sanitizes, then calls this with XML_PARSE_OLDSAX | XML_PARSE_NOENT.
        // The bits it does not handle (XINCLUDE, NOXINCNODE, and the later
        // releases' NO_XXE and SKIP_IDS) are returned.
        const ALL_MASK: c_int = XML_PARSE_RECOVER
            | XML_PARSE_NOENT
            | XML_PARSE_DTDLOAD
            | XML_PARSE_DTDATTR
            | XML_PARSE_DTDVALID
            | XML_PARSE_NOERROR
            | XML_PARSE_NOWARNING
            | XML_PARSE_PEDANTIC
            | XML_PARSE_NOBLANKS
            | XML_PARSE_SAX1
            | XML_PARSE_NONET
            | XML_PARSE_NODICT
            | XML_PARSE_NSCLEAN
            | XML_PARSE_NOCDATA
            | XML_PARSE_COMPACT
            | XML_PARSE_OLD10
            | XML_PARSE_NOBASEFIX
            | XML_PARSE_HUGE
            | XML_PARSE_OLDSAX
            | XML_PARSE_IGNORE_ENC
            | XML_PARSE_BIG_LINES;
        unsafe {
            let before = (*ctxt).options;
            crate::libxml2::abi::exports_parser::apply_options(ctxt, options & ALL_MASK);
            (*ctxt).options |= before;
            (*ctxt).linenumbers = 1;
        }
        options & !ALL_MASK
    })
}

/// Parse a well-balanced chunk (for push parsing).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserErrors xmlParseChunk(xmlParserCtxtPtr ctxt,
///                               const char *chunk, int size, int terminate);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlParseChunk(
    ctxt: *mut _xmlParserCtxt,
    chunk: *const c_char,
    size: c_int,
    terminate: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| {
        // SAFETY: ctxt must be a valid parser context.
        // chunk may be NULL if terminate is set (finalize without data).
        //
        // UPSTREAM-PARITY (parser.c 2.15 xmlParseChunk): NULL context, negative
        // sizes and NULL chunk with positive size all return XML_ERR_ARGUMENT
        // (115), never -1 — HOSTILE-ABI B10/B13/D2.
        if ctxt.is_null() || size < 0 || (chunk.is_null() && size > 0) {
            return XML_ERR_ARGUMENT;
        }
        crate::libxml2::xml::parser::helpers::parse_chunk(ctxt, chunk, size, terminate)
    })
}

/// Create a memory parser input buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserInputBufferPtr xmlParserInputBufferCreateMem(const char *buffer, int size, int enc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlParserInputBufferCreateMem(
    buffer: *const c_char,
    size: c_int,
    enc: c_int,
) -> *mut _xmlParserInputBuffer {
    crate::libxml2::c_heap(|| {
        // SAFETY: buffer must be valid with at least `size` bytes.
        if buffer.is_null() || size <= 0 {
            return ptr::null_mut();
        }
        // UPSTREAM-PARITY (xmlIO.c xmlParserInputBufferCreateMem): the content
        // is copied into the buffer (readcallback stays NULL — PHP's
        // XMLReader::XML()/fromString() parse from the buffer's own bytes).
        // The enc argument selects an input converter upstream; the candidate
        // parser handles declared encodings itself, so it is not stored.
        let _ = enc;
        crate::libxml2::xml::parser::helpers::alloc_parser_input_buffer_with_mem(buffer, size)
    })
}

/// Create a file parser input buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserInputBufferPtr xmlParserInputBufferCreateFilename(const char *URI, int enc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlParserInputBufferCreateFilename(
    URI: *const c_char,
    enc: c_int,
) -> *mut _xmlParserInputBuffer {
    crate::libxml2::c_heap(|| {
        // SAFETY: URI must be a valid C string or NULL.
        if URI.is_null() {
            return ptr::null_mut();
        }
        // UPSTREAM-PARITY (xmlIO.c __xmlParserInputBufferCreateFilename,
        // 2.9.14): the registered input callbacks are tried newest first;
        // the first whose match callback accepts the URI and whose open
        // callback succeeds reads it. Otherwise the default file (and HTTP)
        // opener does, and an unreadable URI gives NULL.
        if let Some(buf) =
            crate::libxml2::abi::exports_parser::input_buffer_from_callbacks(URI, enc)
        {
            return buf;
        }
        crate::libxml2::xml::io::input_buffer_create_file(URI, enc)
    })
}

/// Create an I/O parser input buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserInputBufferPtr xmlParserInputBufferCreateIO(
///     xmlInputReadCallback ioread, xmlInputCloseCallback ioclose,
///     void *ioctx, int enc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlParserInputBufferCreateIO(
    ioread: Option<xmlInputReadCallback>,
    ioclose: Option<xmlInputCloseCallback>,
    ioctx: *mut c_void,
    enc: c_int,
) -> *mut _xmlParserInputBuffer {
    crate::libxml2::c_heap(|| {
        // SAFETY: ioread must be a valid callback if Some. ioctx may be NULL.
        let buf = crate::libxml2::xml::parser::helpers::alloc_parser_input_buffer();
        if !buf.is_null() {
            (*buf).readcallback = ioread;
            (*buf).closecallback = ioclose;
            (*buf).context = ioctx;
            // UPSTREAM-PARITY (xmlIO.c xmlAllocParserInputBuffer, 2.9.14): a
            // known encoding gets its (static, registry-owned) handler.
            if enc != crate::libxml2::abi::types::xmlCharEncoding::XML_CHAR_ENCODING_NONE as c_int {
                (*buf).encoder = crate::libxml2::xml::encoding::xmlGetCharEncodingHandler(enc);
            }
        }
        buf
    })
}

/// Free a parser input buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeParserInputBuffer(xmlParserInputBufferPtr buf);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeParserInputBuffer(buf: *mut _xmlParserInputBuffer) {
    crate::libxml2::c_heap(|| {
        if buf.is_null() {
            return;
        }
        crate::libxml2::xml::parser::helpers::free_parser_input_buffer(buf);
    })
}

/// Create a new parser input.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserInputPtr xmlNewInputFromFile(xmlParserCtxtPtr ctxt, const char *filename);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlNewInputFromFile(
    ctxt: *mut _xmlParserCtxt,
    filename: *const c_char,
) -> *mut _xmlParserInput {
    crate::libxml2::c_heap(|| {
        // UPSTREAM-PARITY (parserInternals.c xmlNewInputFromFile): open the file
        // through xmlParserInputBufferCreateFilename, wrap it in an input whose
        // base/cur/end reference the buffer's content, and own a copy of the
        // filename (freed by xmlFreeInputStream). The pre-fix export cast a
        // `_xmlParserInputBuffer*` straight to `_xmlParserInput*`, so any consumer
        // that actually used the result (lxml's `resolve_filename` document
        // loader) crashed reading the mismatched struct.
        if filename.is_null() {
            return ptr::null_mut();
        }
        let _ = ctxt;
        let buf = unsafe {
            crate::libxml2::abi::exports_parser::input_buffer_from_filename(
                filename,
                xmlCharEncoding::XML_CHAR_ENCODING_NONE as c_int,
            )
        };
        if buf.is_null() {
            return ptr::null_mut();
        }
        let input = unsafe { crate::libxml2::abi::exports_parser::parser_input_from_buf_pub(buf) };
        if input.is_null() {
            crate::libxml2::xml::io::input_buffer_free(buf);
            return ptr::null_mut();
        }
        unsafe {
            (*input).filename = crate::libxml2::xml::string::xml_strdup(filename as *const xmlChar)
                as *const c_char;
        }
        input
    })
}

/// Free a parser input.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeInputStream(xmlParserInputPtr input);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeInputStream(input: *mut _xmlParserInput) {
    crate::libxml2::c_heap(|| {
        if input.is_null() {
            return;
        }
        crate::libxml2::xml::parser::helpers::free_parser_input(input);
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 8. I/O
// ═══════════════════════════════════════════════════════════════════════════════

/// Create an output buffer for a file.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlOutputBufferPtr xmlOutputBufferCreateFilename(const char *URI,
///                                                  xmlCharEncodingHandlerPtr encoder,
///                                                  int compression);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferCreateFilename(
    URI: *const c_char,
    encoder: *mut c_void,
    compression: c_int,
) -> *mut _xmlOutputBuffer {
    crate::libxml2::c_heap(|| {
        if URI.is_null() {
            return ptr::null_mut();
        }
        // UPSTREAM-PARITY (xmlIO.c xmlOutputBufferCreateFilename): a default
        // create-filename callback registered via xmlOutputBufferCreateFilenameDefault
        // is consulted first (PHP installs php_libxml_output_buffer_create_filename at
        // request init, so every filename open routes through the PHP streams layer);
        // otherwise the builtin file open runs.
        crate::libxml2::xml::io::output_buffer_create_filename_routed(
            URI,
            encoder as *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
            compression,
        )
    })
}

/// Create an output buffer for a file descriptor.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlOutputBufferPtr xmlOutputBufferCreateFd(int fd,
///                                            xmlCharEncodingHandlerPtr encoder);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferCreateFd(
    fd: c_int,
    encoder: *mut c_void,
) -> *mut _xmlOutputBuffer {
    crate::libxml2::c_heap(|| {
        if fd < 0 {
            return ptr::null_mut();
        }
        crate::libxml2::xml::io::output_buffer_create_fd(
            fd,
            encoder as *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
        )
    })
}

/// Create an output buffer from I/O callbacks.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlOutputBufferPtr xmlOutputBufferCreateIO(
///     xmlOutputWriteCallback iowrite, xmlOutputCloseCallback ioclose,
///     void *ioctx, xmlCharEncodingHandlerPtr encoder);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferCreateIO(
    iowrite: Option<xmlOutputWriteCallback>,
    ioclose: Option<xmlOutputCloseCallback>,
    ioctx: *mut c_void,
    encoder: *mut c_void,
) -> *mut _xmlOutputBuffer {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::io::output_buffer_create_io(
            iowrite,
            ioclose,
            ioctx,
            encoder as *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
        )
    })
}

/// Free an output buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlOutputBufferClose(xmlOutputBufferPtr out);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferClose(out: *mut _xmlOutputBuffer) -> c_int {
    crate::libxml2::c_heap(|| {
        if out.is_null() {
            return -1;
        }
        crate::libxml2::xml::io::output_buffer_close(out)
    })
}

/// Flush an output buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlOutputBufferFlush(xmlOutputBufferPtr out);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferFlush(out: *mut _xmlOutputBuffer) -> c_int {
    crate::libxml2::c_heap(|| {
        if out.is_null() {
            return -1;
        }
        crate::libxml2::xml::io::output_buffer_flush(out)
    })
}

/// Write to an output buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlOutputBufferWrite(xmlOutputBufferPtr out, int len, const char *data);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferWrite(
    out: *mut _xmlOutputBuffer,
    len: c_int,
    data: *const c_char,
) -> c_int {
    crate::libxml2::c_heap(|| {
        // UPSTREAM-PARITY (xmlIO.c xmlOutputBufferWrite): a zero-length write
        // is a legal no-op returning 0 — PHP's W3C DOM-Parsing serializer
        // (ext/dom xml_serializer.c dom_xml_common_text_serialization) issues
        // xmlOutputBufferWrite(out, 0, p) when a text/attribute run starts with
        // a character that needs escaping; -1 there aborts the whole save with
        // "Could not save document".
        if out.is_null() || data.is_null() || len < 0 {
            return -1;
        }
        if len == 0 {
            return 0;
        }
        crate::libxml2::xml::io::output_buffer_write(out, len, data)
    })
}

/// Write a string to an output buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlOutputBufferWriteString(xmlOutputBufferPtr out, const char *str);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferWriteString(
    out: *mut _xmlOutputBuffer,
    str: *const c_char,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if str.is_null() {
            return 0;
        }
        unsafe { xmlOutputBufferWrite(out, xmlStrlen(str as *const xmlChar), str) }
    })
}

/// Allocate an output buffer with no I/O target (upstream xmlAllocOutputBuffer).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlOutputBufferPtr xmlAllocOutputBuffer(xmlCharEncodingHandlerPtr encoder);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlAllocOutputBuffer(encoder: *mut c_void) -> *mut _xmlOutputBuffer {
    crate::libxml2::c_heap(|| {
        let out = crate::libxml2::xml::io::output_buffer_create(
            encoder as *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
        );
        out
    })
}

/// Create an output buffer that writes into a `_xmlBuffer` (upstream
/// xmlOutputBufferCreateBuffer).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlOutputBufferPtr xmlOutputBufferCreateBuffer(xmlBufferPtr buffer,
///                                                xmlCharEncodingHandlerPtr encoder);
/// ```
///
/// # SAFETY
///
/// - `buffer` must be a valid `_xmlBuffer`.
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferCreateBuffer(
    buffer: *mut crate::libxml2::abi::structs::_xmlBuffer,
    encoder: *mut c_void,
) -> *mut _xmlOutputBuffer {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::io::output_buffer_create_buffer(
            buffer,
            encoder as *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
        )
    })
}

/// Create an output buffer writing to a `FILE *` (upstream
/// xmlOutputBufferCreateFile): the FILE is the I/O context with a
/// write callback wrapping `fwrite` and a close callback wrapping `fflush`.
///
/// # SAFETY
///
/// - `file` must be a valid `FILE *` or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferCreateFile(
    file: *mut libc::FILE,
    encoder: *mut c_void,
) -> *mut _xmlOutputBuffer {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::io::output_buffer_create_file(
            file,
            encoder as *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
        )
    })
}

/// Get the current content of an output buffer (upstream xmlOutputBufferGetContent).
///
/// # SAFETY
///
/// - `out` must be a valid output buffer.
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferGetContent(out: *mut _xmlOutputBuffer) -> *const c_char {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::io::output_buffer_get_content(out) as *const c_char
    })
}

/// Get the number of bytes currently in the output buffer (upstream
/// xmlOutputBufferGetSize: `size_t`, 0 on NULL/error — 11.1-Z.3 signature
/// court: the pre-Z.3 candidate returned `int` with -1 on error).
///
/// # SAFETY
///
/// - `out` must be a valid output buffer.
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferGetSize(out: *mut _xmlOutputBuffer) -> usize {
    crate::libxml2::c_heap(|| crate::libxml2::xml::io::output_buffer_get_size(out))
}

/// Write to an output buffer, escaping special characters with the given
/// escape function (upstream xmlOutputBufferWriteEscape).
///
/// # SAFETY
///
/// - `out` must be a valid output buffer; `str` a NUL-terminated string;
///   `escaping` a valid escape callback or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferWriteEscape(
    out: *mut _xmlOutputBuffer,
    str: *const xmlChar,
    escaping: Option<xmlCharEncodingOutputFunc>,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if out.is_null() || str.is_null() {
            return -1;
        }
        crate::libxml2::xml::io::output_buffer_write_escape(out, str, escaping)
    })
}

/// Set/query the default output-buffer filename callback
/// (upstream xmlOutputBufferCreateFilenameDefault).
///
/// Stored per-thread in the same cell the I/O layer consults
/// (`xml::globals::OUTPUT_CREATE_FILENAME`, upstream's
/// `xmlOutputBufferCreateFilenameValue`), which
/// `__xmlOutputBufferCreateFilenameValue` points at.
///
/// # SAFETY
///
/// - `func` must be a valid function pointer or NULL.
/// - The previous value (NULL when none was registered) is returned.
#[no_mangle]
pub unsafe extern "C" fn xmlOutputBufferCreateFilenameDefault(
    func: Option<
        unsafe extern "C" fn(
            *const c_char,
            *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
            c_int,
        ) -> *mut _xmlOutputBuffer,
    >,
) -> Option<
    unsafe extern "C" fn(
        *const c_char,
        *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
        c_int,
    ) -> *mut _xmlOutputBuffer,
> {
    crate::libxml2::c_heap(|| {
        // UPSTREAM-PARITY (xmlIO.c): set only when func is non-NULL, return the
        // previously registered value (NULL when none). Same per-thread slot the
        // thrDef variant and the I/O routing consult.
        let old = crate::libxml2::xml::globals::get_output_buffer_create_filename_value();
        if func.is_some() {
            crate::libxml2::xml::globals::set_output_buffer_create_filename_value(func);
        }
        old
    })
}

/// `xmlOutputBufferPtr __xmlOutputBufferCreateFilename(const char *URI,
/// xmlCharEncodingHandlerPtr encoder, int compression)`: libxml2's own
/// output factory, which `xmlOutputBufferCreateFilename` calls when no
/// default callback is registered (xmlIO.c, 2.9.14 and later), and which a
/// registered callback may fall back to (php-libxml's `raw/io.rs` does). On
/// failure it returns NULL and leaves the encoder to the caller, as 2.9.14
/// does. The pointer to the registered callback is
/// `__xmlOutputBufferCreateFilenameValue` (data_globals.rs).
///
/// # SAFETY
///
/// - `URI` must be NULL or a valid NUL-terminated string; `encoder` NULL or
///   a valid handler that outlives the buffer.
#[no_mangle]
pub unsafe extern "C" fn __xmlOutputBufferCreateFilename(
    URI: *const c_char,
    encoder: *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
    compression: c_int,
) -> *mut _xmlOutputBuffer {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::io::output_buffer_create_filename(URI, encoder, compression)
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 9. Dictionary
// ═══════════════════════════════════════════════════════════════════════════════

/// Create a new dictionary.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDictPtr xmlDictCreate(void);
/// ```
#[no_mangle]
pub extern "C" fn xmlDictCreate() -> *mut c_void {
    crate::libxml2::c_heap(|| {
        // The creator holds the base reference (Dict.ref_count = 1, upstream
        // ref_counter); xmlDictReference adds to it and xmlDictFree decrements,
        // freeing the dictionary when it reaches zero. The count lives in the
        // shared dict memory (R-000177: cross-DSO coherent).
        crate::libxml2::xml::dictionary::dict_create() as *mut c_void
    })
}

/// Create a sub-dictionary.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDictPtr xmlDictCreateSub(xmlDictPtr sub);
/// ```
#[no_mangle]
pub extern "C" fn xmlDictCreateSub(sub: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        // Base reference lives in the shared dict memory (Dict.ref_count).
        unsafe {
            crate::libxml2::xml::dictionary::dict_create_sub(
                sub as *mut crate::libxml2::xml::dictionary::Dict,
            ) as *mut c_void
        }
    })
}

/// Look up a string in the dictionary.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// const xmlChar *xmlDictLookup(xmlDictPtr dict, const xmlChar *name, int len);
/// ```
///
/// Returns an interned string pointer (valid as long as the dictionary exists).
/// - If `len` < 0, `name` must be null-terminated.
/// - If `len` >= 0, exactly `len` bytes are used.
#[no_mangle]
pub unsafe extern "C" fn xmlDictLookup(
    dict: *mut c_void,
    name: *const xmlChar,
    len: c_int,
) -> *const xmlChar {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::dictionary::dict_lookup(
            dict as *mut crate::libxml2::xml::dictionary::Dict,
            name,
            len,
        )
    })
}

/// Check if a string exists in the dictionary.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// const xmlChar *xmlDictExists(xmlDictPtr dict, const xmlChar *name, int len);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlDictExists(
    dict: *mut c_void,
    name: *const xmlChar,
    len: c_int,
) -> *const xmlChar {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::dictionary::dict_exists(
            dict as *mut crate::libxml2::xml::dictionary::Dict,
            name,
            len,
        )
    })
}

/// Query dictionary size.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlDictSize(const xmlDictPtr dict);
/// ```
#[no_mangle]
pub const extern "C" fn xmlDictSize(dict: *const c_void) -> c_int {
    {
        crate::libxml2::xml::dictionary::dict_size(
            dict as *const crate::libxml2::xml::dictionary::Dict,
        )
    }
}

/// Free a dictionary.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlDictFree(xmlDictPtr dict);
/// ```
///
/// The reference counter added by `xmlDictReference` is honored: the
/// underlying dictionary is destroyed only when the last reference is
/// released (the base owner counts as one implicit reference).
#[no_mangle]
pub extern "C" fn xmlDictFree(dict: *mut c_void) {
    crate::libxml2::c_heap(|| {
        if dict.is_null() {
            return;
        }
        // The reference count lives IN the shared dict memory (R-000177): a
        // decrement through one DSO observes references made through every
        // other DSO, so a dict created by libxml2.so.16 is never freed early by
        // libxslt.so.1's teardown. The pre-fix per-DSO side table partitioned
        // the count and unconditionally freed unknown dicts.
        let d = dict as *mut crate::libxml2::xml::dictionary::Dict;
        let prev = unsafe {
            (*d).ref_count
                .fetch_sub(1, core::sync::atomic::Ordering::Relaxed)
        };
        if prev == 1 {
            unsafe {
                crate::libxml2::xml::dictionary::dict_free(
                    dict as *mut crate::libxml2::xml::dictionary::Dict,
                )
            };
        }
    })
}

/// Set the dictionary size limit.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// size_t xmlDictSetLimit(xmlDictPtr dict, size_t limit);
/// ```
#[no_mangle]
pub extern "C" fn xmlDictSetLimit(dict: *mut c_void, limit: usize) -> usize {
    crate::libxml2::c_heap(|| {
        {
            crate::libxml2::xml::dictionary::dict_set_limit(
                dict as *mut crate::libxml2::xml::dictionary::Dict,
                limit,
            )
        }
    })
}

/// Get current dictionary usage.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// size_t xmlDictGetUsage(const xmlDictPtr dict);
/// ```
#[no_mangle]
pub extern "C" fn xmlDictGetUsage(dict: *const c_void) -> usize {
    crate::libxml2::c_heap(|| {
        {
            crate::libxml2::xml::dictionary::dict_get_usage(
                dict as *mut crate::libxml2::xml::dictionary::Dict,
            )
        }
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 10. Hash Table
// ═══════════════════════════════════════════════════════════════════════════════

/// Create a new hash table.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlHashTablePtr xmlHashCreate(int size);
/// ```
#[no_mangle]
pub extern "C" fn xmlHashCreate(size: c_int) -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::hash::hash_create(size) as *mut c_void)
}

/// Create a new hash table with a dictionary.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlHashTablePtr xmlHashCreateDict(int size, xmlDictPtr dict);
/// ```
#[no_mangle]
pub extern "C" fn xmlHashCreateDict(size: c_int, dict: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::hash::hash_create_dict(size, dict) as *mut c_void
    })
}

/// Free a hash table.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlHashFree(xmlHashTablePtr table, xmlHashDeallocator f);
/// ```
#[no_mangle]
pub extern "C" fn xmlHashFree(
    table: *mut c_void,
    f: Option<unsafe extern "C" fn(*mut c_void, *mut xmlChar)>,
) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_free(table as *mut crate::libxml2::xml::hash::HashTable, f)
    })
}

/// Add an entry to a hash table.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlHashAddEntry(xmlHashTablePtr table, const xmlChar *name, void *userdata);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlHashAddEntry(
    table: *mut c_void,
    name: *const xmlChar,
    userdata: *mut c_void,
) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_add_entry(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
            userdata,
        )
    })
}

/// Add a 2-key entry.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlHashAddEntry2(xmlHashTablePtr table, const xmlChar *name,
///                      const xmlChar *name2, void *userdata);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlHashAddEntry2(
    table: *mut c_void,
    name: *const xmlChar,
    name2: *const xmlChar,
    userdata: *mut c_void,
) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_add_entry2(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
            name2,
            userdata,
        )
    })
}

/// Add a 3-key entry.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlHashAddEntry3(xmlHashTablePtr table, const xmlChar *name,
///                      const xmlChar *name2, const xmlChar *name3, void *userdata);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlHashAddEntry3(
    table: *mut c_void,
    name: *const xmlChar,
    name2: *const xmlChar,
    name3: *const xmlChar,
    userdata: *mut c_void,
) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_add_entry3(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
            name2,
            name3,
            userdata,
        )
    })
}

/// Update or add an entry.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlHashUpdateEntry(xmlHashTablePtr table, const xmlChar *name,
///                        void *userdata, xmlHashDeallocator f);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlHashUpdateEntry(
    table: *mut c_void,
    name: *const xmlChar,
    userdata: *mut c_void,
    f: Option<unsafe extern "C" fn(*mut c_void, *mut xmlChar)>,
) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_update_entry(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
            userdata,
            f,
        )
    })
}

/// Update or add a 2-key entry.
#[no_mangle]
pub unsafe extern "C" fn xmlHashUpdateEntry2(
    table: *mut c_void,
    name: *const xmlChar,
    name2: *const xmlChar,
    userdata: *mut c_void,
    f: Option<unsafe extern "C" fn(*mut c_void, *mut xmlChar)>,
) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_update_entry2(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
            name2,
            userdata,
            f,
        )
    })
}

/// Update or add a 3-key entry.
#[no_mangle]
pub unsafe extern "C" fn xmlHashUpdateEntry3(
    table: *mut c_void,
    name: *const xmlChar,
    name2: *const xmlChar,
    name3: *const xmlChar,
    userdata: *mut c_void,
    f: Option<unsafe extern "C" fn(*mut c_void, *mut xmlChar)>,
) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_update_entry3(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
            name2,
            name3,
            userdata,
            f,
        )
    })
}

/// Look up an entry.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void *xmlHashLookup(xmlHashTablePtr table, const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlHashLookup(table: *mut c_void, name: *const xmlChar) -> *mut c_void {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_lookup(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
        )
    })
}

/// Look up a 2-key entry.
#[no_mangle]
pub unsafe extern "C" fn xmlHashLookup2(
    table: *mut c_void,
    name: *const xmlChar,
    name2: *const xmlChar,
) -> *mut c_void {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_lookup2(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
            name2,
        )
    })
}

/// Look up a 3-key entry.
#[no_mangle]
pub unsafe extern "C" fn xmlHashLookup3(
    table: *mut c_void,
    name: *const xmlChar,
    name2: *const xmlChar,
    name3: *const xmlChar,
) -> *mut c_void {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_lookup3(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
            name2,
            name3,
        )
    })
}

/// Get the size of a hash table.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlHashSize(xmlHashTablePtr table);
/// ```
#[no_mangle]
pub extern "C" fn xmlHashSize(table: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::hash::hash_size(table as *mut crate::libxml2::xml::hash::HashTable)
    })
}

/// Remove an entry.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlHashRemoveEntry(xmlHashTablePtr table, const xmlChar *name,
///                        xmlHashDeallocator f);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlHashRemoveEntry(
    table: *mut c_void,
    name: *const xmlChar,
    f: Option<unsafe extern "C" fn(*mut c_void, *mut xmlChar)>,
) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_remove_entry(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
            f,
        )
    })
}

/// Remove a 2-key entry.
#[no_mangle]
pub unsafe extern "C" fn xmlHashRemoveEntry2(
    table: *mut c_void,
    name: *const xmlChar,
    name2: *const xmlChar,
    f: Option<unsafe extern "C" fn(*mut c_void, *mut xmlChar)>,
) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_remove_entry2(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
            name2,
            f,
        )
    })
}

/// Remove a 3-key entry.
#[no_mangle]
pub unsafe extern "C" fn xmlHashRemoveEntry3(
    table: *mut c_void,
    name: *const xmlChar,
    name2: *const xmlChar,
    name3: *const xmlChar,
    f: Option<unsafe extern "C" fn(*mut c_void, *mut xmlChar)>,
) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_remove_entry3(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
            name2,
            name3,
            f,
        )
    })
}

/// Scan a hash table with a scanner function.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlHashScan(xmlHashTablePtr table, xmlHashScanner f, void *data);
/// ```
#[no_mangle]
pub extern "C" fn xmlHashScan(table: *mut c_void, f: Option<xmlHashScanner>, data: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_scan(
            table as *mut crate::libxml2::xml::hash::HashTable,
            f,
            data,
        )
    })
}

/// Scan a hash table with a full scanner function.
#[no_mangle]
pub extern "C" fn xmlHashScanFull(
    table: *mut c_void,
    f: Option<xmlHashScannerFull>,
    data: *mut c_void,
) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_scan_full(
            table as *mut crate::libxml2::xml::hash::HashTable,
            f,
            data,
        )
    })
}

/// Copy a hash table.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlHashTablePtr xmlHashCopy(xmlHashTablePtr table, xmlHashCopier f);
/// ```
#[no_mangle]
pub extern "C" fn xmlHashCopy(
    table: *mut c_void,
    f: Option<unsafe extern "C" fn(*mut c_void, *const xmlChar) -> *mut c_void>,
) -> *mut c_void {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_copy(table as *mut crate::libxml2::xml::hash::HashTable, f)
            as *mut c_void
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 11. List
// ═══════════════════════════════════════════════════════════════════════════════

/// Create a new list.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlListPtr xmlListCreate(xmlListDeallocator deallocator,
///                          xmlListDataCompare compare);
/// ```
#[no_mangle]
pub extern "C" fn xmlListCreate(
    deallocator: Option<unsafe extern "C" fn(*mut c_void)>,
    compare: Option<unsafe extern "C" fn(*const c_void, *const c_void) -> c_int>,
) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::list::list_create(deallocator, compare) as *mut c_void
    })
}

/// Delete a list.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlListDelete(xmlListPtr list);
/// ```
#[no_mangle]
pub extern "C" fn xmlListDelete(list: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_delete(list as *mut crate::libxml2::xml::list::List)
    })
}

/// Search a list.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void *xmlListSearch(xmlListPtr list, void *data);
/// ```
#[no_mangle]
pub extern "C" fn xmlListSearch(list: *mut c_void, data: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_search(list as *mut crate::libxml2::xml::list::List, data)
    })
}

/// Walk a list.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlListWalk(xmlListPtr list, xmlListWalker walker, void *data);
/// ```
#[no_mangle]
pub extern "C" fn xmlListWalk(
    list: *mut c_void,
    walker: Option<unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int>,
    data: *mut c_void,
) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_walk(
            list as *mut crate::libxml2::xml::list::List,
            walker,
            data,
        )
    })
}

/// Push to back.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlListPushBack(xmlListPtr list, void *data);
/// ```
#[no_mangle]
pub extern "C" fn xmlListPushBack(list: *mut c_void, data: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_push_back(
            list as *mut crate::libxml2::xml::list::List,
            data,
        )
    })
}

/// Push to front.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlListPushFront(xmlListPtr list, void *data);
/// ```
#[no_mangle]
pub extern "C" fn xmlListPushFront(list: *mut c_void, data: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_push_front(
            list as *mut crate::libxml2::xml::list::List,
            data,
        )
    })
}

/// Pop from back.
#[no_mangle]
pub extern "C" fn xmlListPopBack(list: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_pop_back(list as *mut crate::libxml2::xml::list::List)
    })
}

/// Pop from front.
#[no_mangle]
pub extern "C" fn xmlListPopFront(list: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_pop_front(list as *mut crate::libxml2::xml::list::List)
    })
}

/// Insert into sorted list.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlListInsert(xmlListPtr list, void *data);
/// ```
#[no_mangle]
pub extern "C" fn xmlListInsert(list: *mut c_void, data: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_insert(list as *mut crate::libxml2::xml::list::List, data)
    })
}

/// Append to list.
#[no_mangle]
pub extern "C" fn xmlListAppend(list: *mut c_void, data: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_append(list as *mut crate::libxml2::xml::list::List, data)
    })
}

/// Remove first matching element.
#[no_mangle]
pub extern "C" fn xmlListRemoveFirst(list: *mut c_void, data: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_remove_first(
            list as *mut crate::libxml2::xml::list::List,
            data,
        )
    })
}

/// Remove last matching element.
#[no_mangle]
pub extern "C" fn xmlListRemoveLast(list: *mut c_void, data: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_remove_last(
            list as *mut crate::libxml2::xml::list::List,
            data,
        )
    })
}

/// Remove all matching elements.
#[no_mangle]
pub extern "C" fn xmlListRemoveAll(list: *mut c_void, data: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_remove_all(
            list as *mut crate::libxml2::xml::list::List,
            data,
        )
    })
}

/// Clear a list.
#[no_mangle]
pub extern "C" fn xmlListClear(list: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_clear(list as *mut crate::libxml2::xml::list::List)
    })
}

/// Check if list is empty.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlListEmpty(xmlListPtr list);
/// ```
#[no_mangle]
pub extern "C" fn xmlListEmpty(list: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::list::list_empty(list as *mut crate::libxml2::xml::list::List)
    })
}

/// Get front element.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void *xmlListFront(xmlListPtr list);
/// ```
#[no_mangle]
pub extern "C" fn xmlListFront(list: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::list::list_front(list as *mut crate::libxml2::xml::list::List)
    })
}

/// Get back element.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void *xmlListBack(xmlListPtr list);
/// ```
#[no_mangle]
pub extern "C" fn xmlListBack(list: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::list::list_back(list as *mut crate::libxml2::xml::list::List)
    })
}

/// Get list size.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlListSize(xmlListPtr list);
/// ```
#[no_mangle]
pub extern "C" fn xmlListSize(list: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::list::list_size(list as *mut crate::libxml2::xml::list::List)
    })
}

/// Sort a list.
#[no_mangle]
pub extern "C" fn xmlListSort(list: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_sort(list as *mut crate::libxml2::xml::list::List)
    })
}

/// Reverse a list.
#[no_mangle]
pub extern "C" fn xmlListReverse(list: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_reverse(list as *mut crate::libxml2::xml::list::List)
    })
}

/// Reverse a list in-place.
#[no_mangle]
pub extern "C" fn xmlListReverseSplice(list: *mut c_void, list2: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_reverse_splice(
            list as *mut crate::libxml2::xml::list::List,
            list2 as *mut crate::libxml2::xml::list::List,
        )
    })
}

/// Merge two sorted lists.
#[no_mangle]
pub extern "C" fn xmlListMerge(list: *mut c_void, list2: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::list::list_merge(
            list as *mut crate::libxml2::xml::list::List,
            list2 as *mut crate::libxml2::xml::list::List,
        )
    })
}
/// Return the last element of a list (upstream list.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void *xmlListEnd(xmlListPtr l);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlListEnd(l: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::list::list_end(l as *mut crate::libxml2::xml::list::List)
    })
}

/// Reverse-search a list (upstream list.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void *xmlListReverseSearch(xmlListPtr l, void *data);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlListReverseSearch(l: *mut c_void, data: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::list::list_reverse_search(
            l as *mut crate::libxml2::xml::list::List,
            data,
        )
    })
}

/// Walk a list in reverse (upstream list.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlListReverseWalk(xmlListPtr l, xmlListWalker walker, void *data);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlListReverseWalk(
    l: *mut c_void,
    walker: Option<unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int>,
    data: *mut c_void,
) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::list::list_reverse_walk(
            l as *mut crate::libxml2::xml::list::List,
            walker,
            data,
        )
    })
}

/// Duplicate a list (upstream list.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlListPtr xmlListDup(xmlListPtr l);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlListDup(l: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::list::list_dup(l as *mut crate::libxml2::xml::list::List)
            as *mut c_void
    })
}

/// Copy the contents of `old` into the existing list `cur` (upstream
/// list.h — R-000176, the candidate previously passed a copier callback).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlListCopy(xmlListPtr cur, const xmlListPtr old);
/// ```
///
/// Returns 0 on success, 1 on error (upstream list.c).
#[no_mangle]
pub unsafe extern "C" fn xmlListCopy(cur: *mut c_void, old: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::list::list_copy(
            cur as *mut crate::libxml2::xml::list::List,
            old as *mut crate::libxml2::xml::list::List,
        )
    })
}

/// Return the data of a link (upstream list.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void *xmlLinkGetData(xmlLinkPtr lk);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlLinkGetData(lk: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::list::link_get_data(lk))
}

// ═══════════════════════════════════════════════════════════════════════════════
// 12. Buffer
// ═══════════════════════════════════════════════════════════════════════════════

/// Create a new buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlBufferPtr xmlBufferCreate(void);
/// ```
#[no_mangle]
pub extern "C" fn xmlBufferCreate() -> *mut _xmlBuffer {
    crate::libxml2::c_heap(|| {
        // UPSTREAM-PARITY (buf.c 2.15): xmlBufferCreate = size 256, alloc scheme
        // XML_BUFFER_ALLOC_IO, content[0] = 0. (The pre-Phase-13 path used the
        // internal default-size DOUBLEIT helper, which diverged from the oracle
        // for negative/huge CreateSize arguments — HOSTILE-ABI finding.)
        unsafe { xml_buffer_create_upstream(256) }
    })
}

/// Create a new buffer of a given size.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlBufferPtr xmlBufferCreateSize(size_t size);
/// ```
///
/// Upstream buf.c 2.15: `size >= INT_MAX` returns NULL; `size == 0` returns
/// a buffer with a NULL content; otherwise the content is `size + 1` bytes
/// (the extra byte is the NUL terminator). The alloc scheme is
/// XML_BUFFER_ALLOC_IO.
#[no_mangle]
pub extern "C" fn xmlBufferCreateSize(size: usize) -> *mut _xmlBuffer {
    crate::libxml2::c_heap(|| {
        // UPSTREAM-PARITY (buf.c 2.15 xmlBufferCreateSize): sizes at or beyond
        // INT_MAX are rejected up front — a C caller passing -1 (huge size_t)
        // gets NULL exactly like the oracle (HOSTILE-ABI finding).
        if size >= c_int::MAX as usize {
            return ptr::null_mut();
        }
        unsafe { xml_buffer_create_upstream(size) }
    })
}

/// Upstream `xmlBufferCreateSize` body (buf.c 2.15): allocate the struct,
/// then `size + 1` content bytes when size != 0 (zero-size buffers have a
/// NULL content), alloc scheme XML_BUFFER_ALLOC_IO, content[0] = 0.
///
/// # Safety
///
/// - No caller-provided pointers; every allocation is checked for NULL and
///   the struct is freed on content-allocation failure.
unsafe fn xml_buffer_create_upstream(size: usize) -> *mut _xmlBuffer {
    let ret = unsafe { xmlMallocImpl(size_of::<_xmlBuffer>()) as *mut _xmlBuffer };
    if ret.is_null() {
        return ptr::null_mut();
    }
    let sz = if size != 0 { size + 1 } else { 0 };
    unsafe {
        if sz != 0 {
            let content = xmlMallocImpl(sz) as *mut xmlChar;
            if content.is_null() {
                xmlFreeImpl(ret as *mut c_void);
                return ptr::null_mut();
            }
            *content = 0;
            (*ret).content = content;
            (*ret).contentIO = content;
        } else {
            (*ret).content = ptr::null_mut();
            (*ret).contentIO = ptr::null_mut();
        }
        (*ret).use_ = 0;
        (*ret).size = sz as c_uint;
        (*ret).alloc =
            crate::libxml2::abi::types::xmlBufferAllocationScheme::XML_BUFFER_ALLOC_IO as c_int;
    }
    ret
}

/// Create a buffer from a static string.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlBufferPtr xmlBufferCreateStatic(void *mem, size_t size);
/// ```
#[no_mangle]
pub extern "C" fn xmlBufferCreateStatic(mem: *mut c_void, size: usize) -> *mut _xmlBuffer {
    crate::libxml2::c_heap(|| {
        if mem.is_null() || size == 0 {
            return ptr::null_mut();
        }
        crate::libxml2::xml::io::buf_create_static(mem as *const xmlChar, size as c_int)
    })
}

/// Free a buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlBufferFree(xmlBufferPtr buf);
/// ```
#[no_mangle]
pub extern "C" fn xmlBufferFree(buf: *mut _xmlBuffer) {
    crate::libxml2::c_heap(|| crate::libxml2::xml::io::buf_free(buf))
}

/// Empty a buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlBufferEmpty(xmlBufferPtr buf);
/// ```
#[no_mangle]
pub extern "C" fn xmlBufferEmpty(buf: *mut _xmlBuffer) {
    crate::libxml2::c_heap(|| {
        if buf.is_null() {
            return;
        }
        unsafe {
            if !(*buf).content.is_null() {
                *(*buf).content = 0;
            }
            (*buf).use_ = 0;
        }
    })
}

/// Get buffer content.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlBufferContent(const xmlBuffer *buf);
/// ```
#[no_mangle]
pub extern "C" fn xmlBufferContent(buf: *const _xmlBuffer) -> *mut xmlChar {
    crate::libxml2::c_heap(|| crate::libxml2::xml::io::buf_content(buf as *mut _xmlBuffer))
}

/// Get buffer length.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlBufferLength(const xmlBuffer *buf);
/// ```
#[no_mangle]
pub extern "C" fn xmlBufferLength(buf: *const _xmlBuffer) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::io::buf_length(buf as *mut _xmlBuffer))
}

/// Write to a buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlBufferAdd(xmlBufferPtr buf, const xmlChar *str, int len);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlBufferAdd(
    buf: *mut _xmlBuffer,
    str: *const xmlChar,
    len: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::io::buf_add(buf, str, len))
}

/// Write to a buffer at a position.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlBufferAddHead(xmlBufferPtr buf, const xmlChar *str, int len);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlBufferAddHead(
    buf: *mut _xmlBuffer,
    str: *const xmlChar,
    len: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::io::buf_add_head(buf, str, len))
}

/// Write a C string to a buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlBufferCat(xmlBufferPtr buf, const xmlChar *str);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlBufferCat(buf: *mut _xmlBuffer, str: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| {
        if str.is_null() {
            return -1;
        }
        let len = crate::libxml2::xml::string::xml_strlen(str) as c_int;
        crate::libxml2::xml::io::buf_add(buf, str, len)
    })
}

/// Set buffer allocation scheme.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlBufferSetAllocationScheme(xmlBufferPtr buf,
///                                    xmlBufferAllocationScheme scheme);
/// ```
#[no_mangle]
pub extern "C" fn xmlBufferSetAllocationScheme(buf: *mut _xmlBuffer, scheme: c_int) {
    crate::libxml2::c_heap(|| {
        if buf.is_null() {
            return;
        }
        unsafe {
            (*buf).alloc = scheme;
        }
    })
}

/// Shrink buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlBufferShrink(xmlBufferPtr buf, unsigned int len);
/// ```
///
/// Oracle buf.c semantics (11.1-Z.3 alignment): -1 on NULL or `len` larger
/// than the buffer content, 0 for `len == 0`, else the removed byte count.
#[no_mangle]
pub extern "C" fn xmlBufferShrink(buf: *mut _xmlBuffer, len: c_uint) -> c_int {
    crate::libxml2::c_heap(|| {
        if buf.is_null() {
            return -1;
        }
        if len == 0 {
            return 0;
        }
        unsafe {
            let b = &mut *buf;
            if len > b.use_ {
                return -1;
            }
            let remaining = b.use_ - len;
            if remaining > 0 {
                core::ptr::copy(b.content.add(len as usize), b.content, remaining as usize);
            }
            *b.content.add(remaining as usize) = 0;
            b.use_ = remaining;
        }
        len as c_int
    })
}

/// Grow buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlBufferGrow(xmlBufferPtr buf, unsigned int len);
/// ```
#[no_mangle]
pub extern "C" fn xmlBufferGrow(buf: *mut _xmlBuffer, len: c_uint) -> c_int {
    crate::libxml2::c_heap(|| {
        if buf.is_null() || len == 0 {
            return 0;
        }
        let cur_use = unsafe { (*buf).use_ };
        let new_size = cur_use + len + 1;
        crate::libxml2::xml::io::buf_grow(buf, new_size)
    })
}

/// Reserve buffer space.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlBufferReserve(xmlBufferPtr buf, int len);
/// ```
#[no_mangle]
pub extern "C" fn xmlBufferReserve(buf: *mut _xmlBuffer, len: c_int) -> c_int {
    crate::libxml2::c_heap(|| xmlBufferGrow(buf, len as c_uint))
}

/// Detach buffer content.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlBufferDetach(xmlBufferPtr buf);
/// ```
#[no_mangle]
pub extern "C" fn xmlBufferDetach(buf: *mut _xmlBuffer) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if buf.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            let content = (*buf).content;
            (*buf).content = ptr::null_mut();
            (*buf).use_ = 0;
            (*buf).size = 0;
            content
        }
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 13. Encoding
// ═══════════════════════════════════════════════════════════════════════════════

/// Get encoding from a name string.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlCharEncoding xmlGetCharEncoding(const char *name);
/// ```
#[no_mangle]
pub extern "C" fn xmlGetCharEncoding(name: *const c_char) -> c_int {
    crate::libxml2::c_heap(|| {
        if name.is_null() {
            return 0; // XML_CHAR_ENCODING_NONE
        }
        let name_bytes = unsafe {
            let len = libc::strlen(name);
            core::slice::from_raw_parts(name as *const u8, len)
        };
        crate::libxml2::xml::encoding::encoding_from_name(name_bytes) as c_int
    })
}

/// Find an encoding handler.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlCharEncodingHandlerPtr xmlFindCharEncodingHandler(const char *name);
/// ```
#[no_mangle]
pub extern "C" fn xmlFindCharEncodingHandler(name: *const c_char) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        if name.is_null() {
            return ptr::null_mut();
        }
        // Upstream hands the caller an OWNED handler it must release with
        // xmlCharEncCloseFunc (PHP's dom_document_encoding_write closes it after
        // every $dom->encoding= write) — except UTF-8, where the handler is static
        // and close is a no-op. Returning the persistent registry pointer directly
        // would let a non-UTF-8 caller's close free a still-registered handler (the
        // use-after-free behind DOMDocument::$encoding='UTF-16' crashing the next
        // registry lookup). See xmlFindCharEncodingHandler_owned.
        crate::libxml2::xml::encoding::xmlFindCharEncodingHandler_owned(
            name as *const crate::libxml2::abi::types::xmlChar,
        ) as *mut c_void
    })
}

/// Close an encoding handler.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCharEncCloseFunc(xmlCharEncodingHandlerPtr handler);
/// ```
#[no_mangle]
pub extern "C" fn xmlCharEncCloseFunc(handler: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        if handler.is_null() {
            return -1;
        }
        // Upstream xmlCharEncCloseFunc (encoding.c): a handler flagged
        // XML_HANDLER_STATIC (UTF-8's default handler, or any static table
        // handler) is not owned by the caller and must not be released.
        unsafe {
            let h = handler as *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler;
            if (*h).flags & crate::libxml2::xml::encoding::XML_HANDLER_STATIC != 0 {
                return 0;
            }
            if !(*h).name.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl((*h).name as *mut c_void);
            }
            // Run any conversion-context destructor before freeing the struct,
            // matching upstream's ordering (name, then ctxtDtor, then struct).
            if let Some(dtor) = (*h).ctxtDtor {
                if !(*h).inputCtxt.is_null() {
                    dtor((*h).inputCtxt);
                }
                if !(*h).outputCtxt.is_null() {
                    dtor((*h).outputCtxt);
                }
            }
            crate::libxml2::abi::allocator::xmlFreeImpl(handler);
        }
        0
    })
}

/// Convert a block of ISO-8859-1 bytes to UTF-8 (upstream encoding.c
/// `xmlIsolat1ToUTF8`; R-000165 closure).
///
/// `*outlen`/`*inlen` are updated with the bytes produced/consumed; returns
/// the number of bytes written or an xmlCharEncError code.
///
/// # SAFETY
///
/// `out`/`in` must be valid buffers for `*outlen`/`*inlen` bytes.
#[no_mangle]
pub unsafe extern "C" fn xmlIsolat1ToUTF8(
    out: *mut u8,
    outlen: *mut c_int,
    input: *const u8,
    inlen: *mut c_int,
) -> c_int {
    crate::libxml2::c_heap(|| {
        // xmlCharEncError (encoding.h): SUCCESS 0, INTERNAL -1, SPACE -2.
        const XML_ENC_ERR_SPACE: c_int = -2;
        const XML_ENC_ERR_INTERNAL: c_int = -1;
        unsafe {
            if out.is_null() || input.is_null() || outlen.is_null() || inlen.is_null() {
                return XML_ENC_ERR_INTERNAL;
            }
            let outstart = out;
            let instart = input;
            let outend = out.add(*outlen as usize);
            let inend = input.add(*inlen as usize);
            let mut cur = input;
            let mut o = out;
            while cur < inend {
                let c = *cur;
                if c < 0x80 {
                    if o >= outend {
                        break;
                    }
                    *o = c;
                    o = o.add(1);
                } else {
                    if (outend as usize) - (o as usize) < 2 {
                        break;
                    }
                    *o = (c >> 6) | 0xC0;
                    *o.add(1) = (c & 0x3F) | 0x80;
                    o = o.add(2);
                }
                cur = cur.add(1);
            }
            let mut ret = XML_ENC_ERR_SPACE;
            if cur == inend {
                ret = (o as usize - outstart as usize) as c_int;
            }
            *outlen = (o as usize - outstart as usize) as c_int;
            *inlen = (cur as usize - instart as usize) as c_int;
            ret
        }
    })
}

/// Convert a block of UTF-8 to ISO-8859-1 (upstream encoding.c
/// `xmlUTF8ToIsolat1`; R-000165 closure).
///
/// # SAFETY
///
/// `out`/`in` must be valid buffers for `*outlen`/`*inlen` bytes.
#[no_mangle]
pub unsafe extern "C" fn xmlUTF8ToIsolat1(
    out: *mut u8,
    outlen: *mut c_int,
    input: *const u8,
    inlen: *mut c_int,
) -> c_int {
    crate::libxml2::c_heap(|| {
        const XML_ENC_ERR_SPACE: c_int = -2;
        const XML_ENC_ERR_INTERNAL: c_int = -1;
        const XML_ENC_ERR_INPUT: c_int = -3;
        const XML_ENC_ERR_SUCCESS: c_int = 0;
        unsafe {
            if out.is_null() || outlen.is_null() || inlen.is_null() {
                return XML_ENC_ERR_INTERNAL;
            }
            if input.is_null() {
                *inlen = 0;
                *outlen = 0;
                return XML_ENC_ERR_SUCCESS;
            }
            let outstart = out;
            let instart = input;
            let outend = out.add(*outlen as usize);
            let inend = input.add(*inlen as usize);
            let mut cur = input;
            let mut o = out;
            let mut ret = XML_ENC_ERR_SPACE;
            while cur < inend {
                if o >= outend {
                    break;
                }
                let c = *cur;
                if c < 0x80 {
                    *o = c;
                    o = o.add(1);
                } else if (0xC2..=0xC3).contains(&c) {
                    if (inend as usize) - (cur as usize) < 2 {
                        break;
                    }
                    cur = cur.add(1);
                    *o = (c << 6) | (*cur & 0x3F);
                    o = o.add(1);
                } else {
                    ret = XML_ENC_ERR_INPUT;
                    break;
                }
                cur = cur.add(1);
            }
            if ret != XML_ENC_ERR_INPUT {
                ret = (o as usize - outstart as usize) as c_int;
            }
            *outlen = (o as usize - outstart as usize) as c_int;
            *inlen = (cur as usize - instart as usize) as c_int;
            ret
        }
    })
}

/// Return the name of a character encoding (upstream encoding.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// const char *xmlGetCharEncodingName(xmlCharEncoding enc);
/// ```
#[no_mangle]
pub extern "C" fn xmlGetCharEncodingName(enc: c_int) -> *const c_char {
    crate::libxml2::c_heap(|| {
        /* Values outside the local enum resolve against the upstream
         * defaultHandlers table (XML_CHAR_ENCODING_UTF16=23, HTML=24,
         * WINDOWS_1252=31); anything else is unknown (NULL). */
        if !(-1..=22).contains(&enc) {
            return match enc {
                23 => c"UTF-16".as_ptr(),
                24 => c"HTML".as_ptr(),
                31 => c"windows-1252".as_ptr(),
                _ => ptr::null(),
            };
        }
        let e: crate::libxml2::abi::types::xmlCharEncoding = unsafe { core::mem::transmute(enc) };
        crate::libxml2::xml::encoding::xmlGetCharEncodingName(e)
    })
}

/// Parse an encoding name into an xmlCharEncoding value (upstream encoding.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlCharEncoding xmlParseCharEncoding(const char *name);
/// ```
///
/// Returns the encoding value or XML_CHAR_ENCODING_ERROR (-1).
#[no_mangle]
pub extern "C" fn xmlParseCharEncoding(name: *const c_char) -> c_int {
    // libxml2 2.9.14's xmlParseCharEncoding, through the crate's port.
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::abi::port_bridge::parse_char_encoding(name)
    })
}

/// Add an encoding alias (upstream encoding.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlAddEncodingAlias(const char *name, const char *alias);
/// ```
#[no_mangle]
pub extern "C" fn xmlAddEncodingAlias(name: *const c_char, alias: *const c_char) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::encoding::add_encoding_alias(name, alias))
}

/// Delete an encoding alias (upstream encoding.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlDelEncodingAlias(const char *alias);
/// ```
#[no_mangle]
pub extern "C" fn xmlDelEncodingAlias(alias: *const c_char) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::encoding::del_encoding_alias(alias))
}

/// Look up an encoding alias (upstream encoding.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// const char *xmlGetEncodingAlias(const char *alias);
/// ```
#[no_mangle]
pub extern "C" fn xmlGetEncodingAlias(alias: *const c_char) -> *const c_char {
    crate::libxml2::c_heap(|| crate::libxml2::xml::encoding::get_encoding_alias(alias))
}

/// Clean up the encoding alias table (upstream encoding.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlCleanupEncodingAliases(void);
/// ```
#[no_mangle]
pub extern "C" fn xmlCleanupEncodingAliases() {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::encoding::cleanup_encoding_aliases();
    })
}

/// Convert the input buffer using an encoding handler (upstream encoding.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCharEncInFunc(xmlCharEncodingHandler *handler,
///                      xmlBufferPtr out, xmlBufferPtr in);
/// ```
#[no_mangle]
pub extern "C" fn xmlCharEncInFunc(
    handler: *mut c_void,
    out: *mut c_void,
    in_: *mut c_void,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::encoding::xmlCharEncInFunc(
            handler as *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
            out as *mut crate::libxml2::abi::structs::_xmlBuffer,
            in_ as *mut crate::libxml2::abi::structs::_xmlBuffer,
        )
    })
}

/// Convert the output buffer using an encoding handler (upstream encoding.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCharEncOutFunc(xmlCharEncodingHandler *handler,
///                       xmlBufferPtr out, xmlBufferPtr in);
/// ```
#[no_mangle]
pub extern "C" fn xmlCharEncOutFunc(
    handler: *mut c_void,
    out: *mut c_void,
    in_: *mut c_void,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::encoding::xmlCharEncOutFunc(
            handler as *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
            out as *mut crate::libxml2::abi::structs::_xmlBuffer,
            in_ as *mut crate::libxml2::abi::structs::_xmlBuffer,
        )
    })
}

/// Create a new encoding handler (upstream encoding.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlCharEncodingHandlerPtr xmlNewCharEncodingHandler(
///     const char *name, xmlCharEncodingInputFunc input,
///     xmlCharEncodingOutputFunc output);
/// ```
#[no_mangle]
pub extern "C" fn xmlNewCharEncodingHandler(
    name: *const c_char,
    input: crate::libxml2::abi::callbacks::xmlCharEncodingInputFunc,
    output: crate::libxml2::abi::callbacks::xmlCharEncodingOutputFunc,
) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::encoding::xmlNewCharEncodingHandler(name, input, output) as *mut c_void
    })
}

/// Initialize the built-in encoding handlers (upstream encoding.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlInitCharEncodingHandlers(void);
/// ```
#[no_mangle]
pub extern "C" fn xmlInitCharEncodingHandlers() {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::encoding::xmlInitCharEncodingHandlers();
    })
}

/// Clean up the encoding handlers (upstream encoding.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlCleanupCharEncodingHandlers(void);
/// ```
#[no_mangle]
pub extern "C" fn xmlCleanupCharEncodingHandlers() {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::encoding::xmlCleanupCharEncodingHandlers();
    })
}

/// Look up a built-in encoding handler by `xmlCharEncoding` value.
///
/// Returns an `xmlParserErrors` code; on success `*out` receives the static
/// handler (NULL for UTF-8, which needs no conversion).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserErrors xmlLookupCharEncodingHandler(xmlCharEncoding enc,
///                                              xmlCharEncodingHandler **out);
/// ```
#[no_mangle]
pub extern "C" fn xmlLookupCharEncodingHandler(enc: c_int, out: *mut *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::encoding::xmlLookupCharEncodingHandler(enc, out))
}

/// Get the encoding handler for an `xmlCharEncoding` value (deprecated).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlCharEncodingHandler *xmlGetCharEncodingHandler(xmlCharEncoding enc);
/// ```
#[no_mangle]
pub extern "C" fn xmlGetCharEncodingHandler(enc: c_int) -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::encoding::xmlGetCharEncodingHandler(enc))
}

/// Find or create an encoding handler by name for one conversion direction.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserErrors xmlOpenCharEncodingHandler(const char *name, int output,
///                                            xmlCharEncodingHandler **out);
/// ```
#[no_mangle]
pub extern "C" fn xmlOpenCharEncodingHandler(
    name: *const c_char,
    output: c_int,
    out: *mut *mut c_void,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::encoding::xmlOpenCharEncodingHandler(name, output, out)
    })
}

/// Find or create an encoding handler by name with flags and an optional
/// custom conversion implementation.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserErrors xmlCreateCharEncodingHandler(
///     const char *name, xmlCharEncFlags flags, xmlCharEncConvImpl impl,
///     void *implCtxt, xmlCharEncodingHandler **out);
/// ```
#[no_mangle]
pub extern "C" fn xmlCreateCharEncodingHandler(
    name: *const c_char,
    flags: c_int,
    impl_: Option<crate::libxml2::abi::callbacks::xmlCharEncConvImpl>,
    implCtxt: *mut c_void,
    out: *mut *mut c_void,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::encoding::xmlCreateCharEncodingHandler(
            name, flags, impl_, implCtxt, out,
        )
    })
}

/// Create an encoding handler backed by modern conversion callbacks.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserErrors xmlCharEncNewCustomHandler(
///     const char *name, xmlCharEncConvFunc input, xmlCharEncConvFunc output,
///     xmlCharEncConvCtxtDtor ctxtDtor, void *inputCtxt, void *outputCtxt,
///     xmlCharEncodingHandler **out);
/// ```
#[no_mangle]
pub extern "C" fn xmlCharEncNewCustomHandler(
    name: *const c_char,
    input: crate::libxml2::abi::callbacks::xmlCharEncConvFunc,
    output: crate::libxml2::abi::callbacks::xmlCharEncConvFunc,
    ctxtDtor: Option<crate::libxml2::abi::callbacks::xmlCharEncConvCtxtDtor>,
    inputCtxt: *mut c_void,
    outputCtxt: *mut c_void,
    out: *mut *mut c_void,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::encoding::xmlCharEncNewCustomHandler(
            name, input, output, ctxtDtor, inputCtxt, outputCtxt, out,
        )
    })
}

/// Convert an input buffer's encoding.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCharEncInput(xmlParserInputBufferPtr input, int to);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCharEncInput(input: *mut _xmlParserInputBuffer, _to: c_int) -> c_int {
    crate::libxml2::c_heap(|| {
        if input.is_null() {
            return -1;
        }
        let handler =
            (*input).encoder as *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler;
        if handler.is_null() {
            return -1;
        }
        let raw = (*input).raw as *mut crate::libxml2::abi::structs::_xmlBuffer;
        let buf = (*input).buffer as *mut crate::libxml2::abi::structs::_xmlBuffer;
        if raw.is_null() || buf.is_null() {
            return -1;
        }
        crate::libxml2::xml::encoding::char_enc_in(handler, buf, raw)
    })
}

/// Convert an output buffer's encoding.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCharEncOutput(xmlOutputBufferPtr output, int to);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCharEncOutput(output: *mut _xmlOutputBuffer, _to: c_int) -> c_int {
    crate::libxml2::c_heap(|| {
        if output.is_null() {
            return -1;
        }
        let handler =
            (*output).encoder as *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler;
        if handler.is_null() {
            return -1;
        }
        let buf = (*output).buffer as *mut crate::libxml2::abi::structs::_xmlBuffer;
        let conv = (*output).conv as *mut crate::libxml2::abi::structs::_xmlBuffer;
        if buf.is_null() || conv.is_null() {
            return -1;
        }
        crate::libxml2::xml::encoding::char_enc_out(handler, conv, buf)
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// URI
// ═══════════════════════════════════════════════════════════════════════════════

/// Parse a URI string.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlURIPtr xmlParseURI(const char *str);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlParseURI(str: *const c_char) -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::uri::xmlParseURI(str))
}

/// Parse a URI string (raw version).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlURIPtr xmlParseURIRaw(const char *str, int raw);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlParseURIRaw(str: *const c_char, raw: c_int) -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::uri::xmlParseURIRaw(str, raw))
}

/// Free a URI structure.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeURI(xmlURIPtr uri);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeURI(uri: *mut c_void) {
    crate::libxml2::c_heap(|| crate::libxml2::xml::uri::xmlFreeURI(uri))
}

/// Create an empty URI.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlURIPtr xmlCreateURI(void);
/// ```
#[no_mangle]
pub extern "C" fn xmlCreateURI() -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::uri::xmlCreateURI())
}

/// Save a URI structure to a string.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlSaveUri(xmlURIPtr uri);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSaveUri(uri: *mut c_void) -> *mut xmlChar {
    crate::libxml2::c_heap(|| crate::libxml2::xml::uri::xmlSaveUri(uri))
}

/// Parse a URI string into an existing URI structure (upstream uri.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlParseURIReference(xmlURIPtr uri, const char *str);
/// ```
///
/// Returns 0 on success, -1 on failure (the URI structure is left
/// untouched on failure).
///
/// # Safety
///
/// - `uri` must be a valid pointer from `xmlParseURI`/`xmlCreateURI`.
/// - `str` must be a valid null-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn xmlParseURIReference(uri: *mut c_void, str: *const c_char) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::uri::xmlParseURIReference(uri, str))
}

/// Normalize a URI path in place (upstream uri.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlNormalizeURIPath(char *path);
/// ```
///
/// Returns 0 on success, -1 if the path is NULL, not absolute, or contains
/// `..` segments that climb above the root.
///
/// # Safety
///
/// `path` must be a valid writable null-terminated C string buffer.
#[no_mangle]
pub unsafe extern "C" fn xmlNormalizeURIPath(path: *mut c_char) -> c_int {
    // libxml2 2.9.14's xmlNormalizeURIPath, through the crate's port.
    crate::libxml2::c_heap(|| unsafe { crate::libxml2::abi::port_bridge::normalize_uri_path(path) })
}

/// Escape a URI string.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlURIEscapeStr(const xmlChar *str, const xmlChar *list);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlURIEscapeStr(
    str: *const xmlChar,
    list: *const xmlChar,
) -> *mut xmlChar {
    // libxml2 2.9.14's xmlURIEscapeStr, through the crate's port.
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::abi::port_bridge::uri_escape_str(str, list)
    })
}

/// Unescape a URI string.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// char *xmlURIUnescapeString(const char *str, int len, char *target);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlURIUnescapeString(
    str: *const c_char,
    len: c_int,
    target: *mut c_char,
) -> *mut c_char {
    crate::libxml2::c_heap(|| crate::libxml2::xml::uri::xmlURIUnescapeString(str, len, target))
}

// ═══════════════════════════════════════════════════════════════════════════════
// 14. XPath
// ═══════════════════════════════════════════════════════════════════════════════

// ── Helper functions ────────────────────────────────────────────────────

/// Convert an internal `XPathValue` to a C ABI `_xmlXPathObject`.
///
/// The returned pointer is heap-allocated via `xmlMallocZero` and must be
/// freed with `xmlXPathFreeObject`.
///
/// # Safety
///
/// Must be called from a context where `xmlMalloc` is safe to call.
unsafe fn xpath_to_object(val: XPathValue) -> *mut _xmlXPathObject {
    let obj = xmlMallocZero(size_of::<_xmlXPathObject>()) as *mut _xmlXPathObject;
    if obj.is_null() {
        return ptr::null_mut();
    }
    match val {
        XPathValue::NodeSet(ns) => {
            (*obj).type_ = xmlXPathObjectType::XPATH_NODESET as c_int;
            (*obj).nodesetval = ns.to_raw() as *mut c_void;
        }
        XPathValue::Boolean(b) => {
            (*obj).type_ = xmlXPathObjectType::XPATH_BOOLEAN as c_int;
            (*obj).boolval = if b { 1 } else { 0 };
        }
        XPathValue::Number(n) => {
            (*obj).type_ = xmlXPathObjectType::XPATH_NUMBER as c_int;
            (*obj).floatval = n;
        }
        XPathValue::String(s) => {
            (*obj).type_ = xmlXPathObjectType::XPATH_STRING as c_int;
            let bytes = s.as_bytes();
            let len = bytes.len();
            let buf = xmlMallocImpl(len + 1) as *mut xmlChar;
            if !buf.is_null() {
                ptr::copy_nonoverlapping(bytes.as_ptr(), buf, len);
                *buf.add(len) = 0; // null terminator
            }
            (*obj).stringval = buf;
        }
    }
    obj
}

/// Extract an internal `XPathValue` from a C ABI `_xmlXPathObject`.
///
/// # Safety
///
/// `obj` must be a valid, non-null pointer to a properly initialised
/// `_xmlXPathObject`.
unsafe fn object_to_xpathvalue(obj: *mut _xmlXPathObject) -> XPathValue {
    let typ = (*obj).type_;
    if typ == xmlXPathObjectType::XPATH_NODESET as c_int {
        let ns_ptr = (*obj).nodesetval as *mut _xmlNodeSet;
        if ns_ptr.is_null() {
            return XPathValue::NodeSet(NodeSet::new());
        }
        let node_nr = (*ns_ptr).nodeNr;
        let node_tab = (*ns_ptr).nodeTab;
        let mut ns = NodeSet::new();
        if !node_tab.is_null() {
            for i in 0..node_nr as isize {
                let node = *node_tab.add(i as usize);
                ns.push(node);
            }
        }
        XPathValue::NodeSet(ns)
    } else if typ == xmlXPathObjectType::XPATH_BOOLEAN as c_int {
        XPathValue::Boolean((*obj).boolval != 0)
    } else if typ == xmlXPathObjectType::XPATH_NUMBER as c_int {
        XPathValue::Number((*obj).floatval)
    } else if typ == xmlXPathObjectType::XPATH_STRING as c_int {
        let s_ptr = (*obj).stringval;
        if s_ptr.is_null() {
            XPathValue::String(String::new())
        } else {
            let s = CStr::from_ptr(s_ptr as *const c_char)
                .to_string_lossy()
                .into_owned();
            XPathValue::String(s)
        }
    } else if typ == xmlXPathObjectType::XPATH_XSLT_TREE as c_int {
        // A result tree fragment: node-set containing the fragment's
        // document node (matching how global RTF variables are bound), so
        // local RTF variables stringify to their text and remain navigable
        // via exsl:node-set.
        let frag_doc = (*obj).nodesetval as *mut _xmlDoc;
        if frag_doc.is_null() {
            XPathValue::NodeSet(NodeSet::new())
        } else {
            let mut ns = NodeSet::new();
            ns.push(frag_doc as *mut _xmlNode);
            XPathValue::NodeSet(ns)
        }
    } else {
        // Undefined / unknown type — return boolean false as a safe default.
        XPathValue::Boolean(false)
    }
}

/// Public wrapper for `xpath_to_object` (used by the XPath export bridge).
///
/// # Safety
///
/// - `val` is consumed and converted into a heap-allocated `_xmlXPathObject`.
pub unsafe fn xpath_to_object_pub(val: XPathValue) -> *mut _xmlXPathObject {
    xpath_to_object(val)
}

/// Convert an argument value for a C-level XPath function call.
///
/// UPSTREAM-PARITY (transform.c xsltEvalXPathObject / xpath.c
/// xmlXPathNewValueTree): a result tree fragment crosses into a C function as
/// an `XPATH_XSLT_TREE` object whose node-set holds the fragment's document
/// node. lxml unwraps such an object by descending into the document node's
/// children, so a variable bound to inline content arrives as the fragment's
/// top-level elements; a plain `XPATH_NODESET` holding the document node is
/// dropped instead (document nodes are not elements).
///
/// # SAFETY
///
/// - `val` owns only valid node pointers for the duration of the call.
pub unsafe fn xpath_arg_to_object(val: XPathValue) -> *mut _xmlXPathObject {
    if let XPathValue::NodeSet(ns) = &val {
        let nodes: Vec<*mut crate::libxml2::abi::structs::_xmlNode> = ns.iter().collect();
        if nodes.len() == 1 && !nodes[0].is_null() {
            let is_doc = unsafe {
                (*nodes[0]).type_
                    == crate::libxml2::abi::types::xmlElementType::XML_DOCUMENT_NODE as c_int
            };
            if is_doc {
                return unsafe {
                    crate::libxml2::xml::xpath::exports::xmlXPathNewValueTree(nodes[0])
                };
            }
        }
    }
    xpath_to_object(val)
}

/// Public wrapper for `object_to_xpathvalue` (used by the XSLT engine).
///
/// # Safety
///
/// `obj` must be a valid, non-null pointer to a properly initialised
/// `_xmlXPathObject`.
pub unsafe fn object_to_xpathvalue_pub(obj: *mut _xmlXPathObject) -> XPathValue {
    object_to_xpathvalue(obj)
}

// ── Compiled expression registry ────────────────────────────────────────
//
// Compiled XPath expressions are opaque pointers returned by xmlXPathCompile.
// We store them in a global registry keyed by a monotonically increasing ID.

static COMPILED_EXPRS: Lazy<Mutex<HashMap<u64, Box<CompiledExpr>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static NEXT_COMPILED_KEY: Lazy<Mutex<u64>> = Lazy::new(|| Mutex::new(1));

/// Expressions compiled to a streamable pattern (2.9.14 `comp->stream`),
/// under keys from the same counter as [`COMPILED_EXPRS`].
static STREAM_EXPRS: Lazy<Mutex<HashMap<u64, crate::libxml2::xml::xpath::stream::StreamExpr>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// The pattern of a stream-compiled expression, if `comp` is one. It stays
/// valid while the expression is registered: its owner frees it only after
/// the evaluation using it returns.
pub(crate) fn xpath_stream_pattern(
    comp: *mut c_void,
) -> Option<crate::libxml2::abi::exports_automata::xmlPatternPtr> {
    STREAM_EXPRS
        .lock()
        .get(&(comp as u64))
        .map(crate::libxml2::xml::xpath::stream::StreamExpr::pattern)
}

/// The next compiled-expression key.
fn next_compiled_key() -> u64 {
    let mut counter = NEXT_COMPILED_KEY.lock();
    let key = *counter;
    *counter += 1;
    key
}

/// Accessor for the compiled-expression registry (used by the XPath export
/// bridge for `xmlXPathCompiledEval` / `xmlXPathCompiledEvalToBoolean`).
pub(crate) fn xpath_compiled_registry() -> &'static Mutex<HashMap<u64, Box<CompiledExpr>>> {
    &COMPILED_EXPRS
}

// ── C extension-function registry ──────────────────────────────────────
//
// C extension functions registered via xmlXPathRegisterFunc / RegisterFuncNS
// are stored here because the Rust XPathFunction signature is incompatible
// with the C xmlXPathFunction calling convention (the C function expects a
// parser context, not pre-evaluated argument slices). The registration is
// stored faithfully; invoking registered C functions from within the Rust
// evaluator requires a bridge that is not yet implemented.

type CXPathFunc = unsafe extern "C" fn(*mut c_void, c_int);

/// Wrapper around `*mut c_void` that implements `Send` + `Sync` so it can
/// be used as a key in a `Mutex`-protected global `HashMap`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SendSyncPtr(*mut c_void);
unsafe impl Send for SendSyncPtr {}
unsafe impl Sync for SendSyncPtr {}

static C_FUNCTIONS: Lazy<Mutex<HashMap<(SendSyncPtr, String), CXPathFunc>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Look up a C-registered extension function for the context identified by
/// `extra` (the internal XPathContext pointer). Used by
/// `xmlXPathFunctionLookupNS`.
pub(crate) fn xpath_cfunc_lookup(extra: *mut c_void, qualified: &str) -> Option<CXPathFunc> {
    C_FUNCTIONS
        .lock()
        .get(&(SendSyncPtr(extra), qualified.to_string()))
        .copied()
}

/// Drop every C extension-function registration belonging to the context
/// identified by `extra` (upstream `xmlXPathRegisteredFuncsCleanup`).
pub(crate) fn xpath_cfunc_cleanup(extra: *mut c_void) {
    C_FUNCTIONS.lock().retain(|(k, _), _| k.0 != extra);
}

/// Build the Rust-side closure that bridges a C-registered XPath function
/// into the Rust evaluator (see `c_func_call_bridge`). Returns a
/// `BoxedXPathFunction` so the closure is coerced with the higher-ranked
/// signature the evaluator requires.
fn c_func_bridge_closure(c_ctxt: SendSyncPtr, qualified: String) -> BoxedXPathFunction {
    let (local_name, ns_uri) = split_qualified(&qualified);
    Box::new(move |xctx: &mut XPathContext, args: &[XPathValue]| {
        let cc = c_ctxt;
        unsafe {
            // UPSTREAM-PARITY (xpath.c xmlXPathCompOpEval): `ctxt->node` is
            // the node the current step is testing. Consumers read it back
            // during the call — lxml's extension-function context exposes
            // `context_node` from `xpathCtxt->node` (and requires
            // `node->doc == xpathCtxt->doc`) — so mirror the evaluator's live
            // context node and document into the C context first.
            let c = cc.0 as *mut _xmlXPathContext;
            if !c.is_null() {
                (*c).node = xctx.context_node;
                if !xctx.document.is_null() {
                    (*c).doc = xctx.document;
                }
            }
            c_func_call_bridge(c, &qualified, &local_name, ns_uri.as_deref(), args)
        }
    })
}

/// Split a registered function key (`{uri}name` — the Clark notation used by
/// `xmlXPathRegisterFuncNS` — or a bare `name`) into the LOCAL function name
/// and the optional namespace URI. Upstream sets exactly these two on
/// `ctxt->context->function` / `functionURI` before invoking a registered C
/// function (xpath.c xmlXPathCompOpEval), and PHP's dom/xsl trampolines read
/// them back to dispatch to the registered PHP closure.
fn split_qualified(qualified: &str) -> (String, Option<String>) {
    if let Some(rest) = qualified.strip_prefix('{') {
        if let Some(end) = rest.find('}') {
            let uri = rest[..end].to_string();
            let local = rest[end + 1..].to_string();
            return (local, Some(uri));
        }
    }
    (qualified.to_string(), None)
}

/// What 2.9.14's xmlXPathCompOpEval (XPATH_OP_FUNCTION) makes of a C
/// function's return, with the arguments pushed on an empty stack: an error
/// the function set ends the evaluation with no message of its own, and
/// otherwise exactly one value must be left, else XPATH_STACK_ERROR.
///
/// # Safety
///
/// `pc` must be the live parser context the function ran on.
unsafe fn c_function_result(
    pc: *mut crate::libxml2::xml::xpath::parser_context::XmlXPathParserContext,
) -> Result<XPathValue, String> {
    if (*pc).error != 0 {
        return Err(XPATH_FAILED_SILENTLY.to_string());
    }
    if (*pc).value_nr != 1 {
        return Err("Stack usage error".to_string());
    }
    let ret = crate::libxml2::xml::xpath::parser_context::value_pop(pc);
    if ret.is_null() {
        return Err("Stack usage error".to_string());
    }
    let v = object_to_xpathvalue(ret);
    // The popped object is heap-allocated; free it after converting.
    xmlXPathFreeObject(ret);
    Ok(v)
}

/// Call a C-ABI `xmlXPathFunction` through a synthesized
/// `xmlXPathParserContext`: push the evaluated arguments as XPath objects,
/// invoke the function, pop and convert the result — the upstream
/// `xmlXPathCompOpEval` function-call sequence (xpath.c).
///
/// # UPSTREAM-PARITY
///
/// xpath.c xmlXPathCompOpEval (XPATH_OP_FUNCTION) sets the in-context
/// function identity before the call and restores it after:
///
/// ```c
/// oldFunc = ctxt->context->function;
/// oldFuncURI = ctxt->context->functionURI;
/// ctxt->context->function = op->value4;       /* local name */
/// ctxt->context->functionURI = op->cacheURI;  /* resolved ns URI or NULL */
/// func(ctxt, op->value);
/// ctxt->context->function = oldFunc;
/// ctxt->context->functionURI = oldFuncURI;
/// ```
///
/// PHP registers ONE trampoline for every custom-namespace XPath function
/// and dispatches to the PHP closure by reading `ctxt->context->function` /
/// `functionURI`, so without these fields it dereferences garbage
/// (SP-14.3.6-dom O1: return_dom_node_from_xpath / registerPhpFunctionNS
/// segv).
///
/// # SAFETY
///
/// - `fnptr` must be a valid C callback (or None).
/// - `c_ctxt` must be the live C XPath context the callback belongs to.
/// - `name`/`ns_uri` must be the function's local name / namespace being
///   invoked, valid for the duration of the call.
pub(crate) unsafe fn call_c_xpath_function(
    fnptr: Option<unsafe extern "C" fn(*mut c_void, c_int)>,
    c_ctxt: *mut _xmlXPathContext,
    name: &str,
    ns_uri: Option<&str>,
    args: &[XPathValue],
) -> Result<XPathValue, String> {
    let func = match fnptr {
        Some(f) => f,
        None => return Err("XPath: missing C function pointer".to_string()),
    };
    let pc = crate::libxml2::xml::xpath::parser_context::new_parser_context(ptr::null(), c_ctxt);
    if pc.is_null() {
        return Err("XPath: parser-context allocation failure".to_string());
    }
    let mut push_ok = true;
    for v in args {
        let obj = xpath_to_object(v.clone());
        if obj.is_null()
            || crate::libxml2::xml::xpath::parser_context::value_push(pc, obj).is_null()
        {
            push_ok = false;
            break;
        }
    }
    let result = if push_ok {
        // NUL-terminated buffers naming the invoked function, live for the
        // callback duration (upstream op->value4 / op->cacheURI).
        let mut name_nul: Vec<xmlChar> = name.as_bytes().to_vec();
        name_nul.push(0);
        let uri_nul: Option<Vec<xmlChar>> = ns_uri.map(|u| {
            let mut v = u.as_bytes().to_vec();
            v.push(0);
            v
        });
        let saved_function = (*c_ctxt).function;
        let saved_function_uri = (*c_ctxt).functionURI;
        (*c_ctxt).function = name_nul.as_ptr() as *const xmlChar;
        (*c_ctxt).functionURI = uri_nul
            .as_ref()
            .map_or(ptr::null(), |v| v.as_ptr() as *const xmlChar);
        // SAFETY: `func` is a valid C callback; the arguments are on the
        // parser-context value stack exactly as upstream would leave them
        // and the context names the invoked function.
        unsafe { func(pc as *mut c_void, args.len() as c_int) };
        (*c_ctxt).function = saved_function;
        (*c_ctxt).functionURI = saved_function_uri;
        c_function_result(pc)
    } else {
        Err("XPath: failed to push arguments to C function".to_string())
    };
    // Free any objects the C function left on the stack, then the context.
    unsafe {
        loop {
            let leftover = crate::libxml2::xml::xpath::parser_context::value_pop(pc);
            if leftover.is_null() {
                break;
            }
            xmlXPathFreeObject(leftover);
        }
        crate::libxml2::xml::xpath::parser_context::free_parser_context(pc);
    }
    result
}

/// Invoke an XSLT extension / module function through the upstream
/// parser-context protocol, with an upstream-layout context.
///
/// Upstream libxslt stores the transform context in `xmlXPathContext.extra`
/// (XSLT_REGISTER_VARIABLE_LOOKUP, variables.h), and PHP's xsl callbacks
/// read `parser_ctxt->context->extra` DIRECTLY as the
/// `xsltTransformContextPtr` (xsltprocessor.c xsl_proxy_factory). The
/// candidate reserves `extra` for the internal Rust `XPathContext`, so this
/// bridge synthesises a shallow MIRROR of the C context (same doc/node/…,
/// `extra` = transform context) that lives only for the callback duration.
/// The real transform XPath context is left untouched; the function name
/// is set on the mirror (php's call_custom_ns reads `context->function` /
/// `functionURI`), and arguments are pushed in evaluation order (last arg
/// on top) exactly as upstream `xmlXPathCompOpEval` leaves them.
///
/// Returns `Err` when the callback produced no value.
///
/// # Safety
///
/// - `fnptr` must be a C `xmlXPathFunction`-compatible callback.
/// - `tctxt` / `xpath_ctxt` must be the live transform context pair.
/// - `xpath_ctxt` must be the transform context's own `xpathCtxt`.
pub(crate) unsafe fn call_xslt_ext_function(
    fnptr: Option<unsafe extern "C" fn(*mut c_void, c_int)>,
    tctxt: *mut crate::libxml2::abi::structs::_xsltTransformContext,
    xpath_ctxt: *mut _xmlXPathContext,
    name: &str,
    ns_uri: Option<&str>,
    args: &[XPathValue],
) -> Result<XPathValue, String> {
    let func = match fnptr {
        Some(f) => f,
        None => return Err("XPath: missing C function pointer".to_string()),
    };
    if tctxt.is_null() || xpath_ctxt.is_null() {
        return Err("XPath: null XSLT context in extension-function bridge".to_string());
    }
    // Mirror: shallow copy of the C-visible context with `extra` = tctxt
    // (upstream layout that php's proxy code dereferences).
    let mirror = libc::calloc(1, core::mem::size_of::<_xmlXPathContext>()) as *mut _xmlXPathContext;
    if mirror.is_null() {
        return Err("XPath: mirror-context allocation failure".to_string());
    }
    unsafe {
        libc::memcpy(
            mirror as *mut libc::c_void,
            xpath_ctxt as *const libc::c_void,
            core::mem::size_of::<_xmlXPathContext>(),
        );
        (*mirror).extra = tctxt as *mut c_void;
        let pc =
            crate::libxml2::xml::xpath::parser_context::new_parser_context(ptr::null(), mirror);
        if pc.is_null() {
            libc::free(mirror as *mut libc::c_void);
            return Err("XPath: parser-context allocation failure".to_string());
        }
        let mut push_ok = true;
        for v in args {
            let obj = crate::libxml2::abi::exports_xml2::xpath_arg_to_object(v.clone());
            if obj.is_null()
                || crate::libxml2::xml::xpath::parser_context::value_push(pc, obj).is_null()
            {
                push_ok = false;
                break;
            }
        }
        let result = if push_ok {
            // NUL-terminated buffers naming the invoked function, live for
            // the callback duration (upstream op->value4 / op->cacheURI on
            // the eval context).
            let mut name_nul: Vec<xmlChar> = name.as_bytes().to_vec();
            name_nul.push(0);
            let uri_nul: Option<Vec<xmlChar>> = ns_uri.map(|u| {
                let mut v = u.as_bytes().to_vec();
                v.push(0);
                v
            });
            (*mirror).function = name_nul.as_ptr() as *const xmlChar;
            (*mirror).functionURI = uri_nul
                .as_ref()
                .map_or(ptr::null(), |v| v.as_ptr() as *const xmlChar);
            // SAFETY: `func` is a valid C callback; the arguments are on the
            // parser-context value stack exactly as upstream would leave them
            // and the context names the invoked function.
            func(pc as *mut c_void, args.len() as c_int);
            c_function_result(pc)
        } else {
            Err("XPath: failed to push arguments to C function".to_string())
        };
        // Free any objects the C function left on the stack, then the
        // parser context and the mirror.
        loop {
            let leftover = crate::libxml2::xml::xpath::parser_context::value_pop(pc);
            if leftover.is_null() {
                break;
            }
            xmlXPathFreeObject(leftover);
        }
        crate::libxml2::xml::xpath::parser_context::free_parser_context(pc);
        libc::free(mirror as *mut libc::c_void);
        result
    }
}

/// Rust-side wrapper registered in the internal XPathContext when a C
/// extension function is registered (`xmlXPathRegisterFunc[NS]`). This is the
/// parser-context bridge: it synthesises the upstream `xmlXPathParserContext`
/// (value stack + context pointer), pushes the evaluated arguments as XPath
/// objects, invokes the C function, then pops and converts the result — the
/// upstream `xmlXPathCompOpEval` function-call sequence (xpath.c).
unsafe fn c_func_call_bridge(
    c_ctxt: *mut _xmlXPathContext,
    qualified: &str,
    name: &str,
    ns_uri: Option<&str>,
    args: &[XPathValue],
) -> Result<XPathValue, String> {
    if c_ctxt.is_null() {
        return Err("XPath: null context in C function bridge".to_string());
    }
    let func = xpath_cfunc_lookup((*c_ctxt).extra, qualified);
    if func.is_none() {
        return Err(format!("XPath: unknown C function '{}'", qualified));
    }
    unsafe { call_c_xpath_function(func, c_ctxt, name, ns_uri, args) }
}

// ── Public API ─────────────────────────────────────────────────────────

/// Create a new XPath context.
///
/// Allocates a `_xmlXPathContext` and an internal `XPathContext`, storing
/// the latter's pointer in the `extra` field.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathContextPtr xmlXPathNewContext(xmlDocPtr doc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathNewContext(doc: *mut _xmlDoc) -> *mut _xmlXPathContext {
    crate::libxml2::c_heap(|| {
        let ctxt = xmlMallocZero(size_of::<_xmlXPathContext>()) as *mut _xmlXPathContext;
        if ctxt.is_null() {
            return ptr::null_mut();
        }

        // 2.9.14 creates `funcHash` here with xmlHashCreate(0), which draws
        // from __xmlRandom; the functions live elsewhere in this port, but the
        // draw keeps the seed sequence of later tables C's.
        crate::libxml2::xml::dictionary::xml_random();

        // Initialise the C ABI context fields.
        (*ctxt).doc = doc;
        (*ctxt).node = ptr::null_mut();
        // 2.9.14 xpath.c xmlXPathNewContext: no context list yet, so a
        // top-level position() or last() is an error until a caller sets them.
        (*ctxt).contextSize = -1;
        (*ctxt).proximityPosition = -1;

        // Create the internal XPathContext and store it in `extra`.
        let mut internal = Box::new(XPathContext::new(doc));
        internal.context_size = -1;
        internal.context_position = -1;
        internal.proximity_position = -1;
        // UPSTREAM-PARITY: the standard function library is implicitly available
        // in every context (upstream compiles it in; xmlXPathRegisterAllFunctions
        // is a no-op since 2.14.0). Core built-ins are served by the static
        // lookup_core_function table (Phase 16.5.9) — no per-context copy.
        internal.c_context = ctxt;
        (*ctxt).extra = Box::into_raw(internal) as *mut c_void;

        ctxt
    })
}

/// Deallocator for `xmlXPathContext.nsHash` payloads (strdup'd namespace
/// URIs; upstream `xmlXPathFreeContext` / `xmlXPathRegisteredNsCleanup` pass
/// `xmlFree`).
pub(crate) unsafe extern "C" fn free_ns_uri_payload(payload: *mut c_void, _key: *mut xmlChar) {
    if !payload.is_null() {
        crate::libxml2::abi::allocator::xmlFreeImpl(payload);
    }
}

/// Free an XPath context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlXPathFreeContext(xmlXPathContextPtr ctxt);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathFreeContext(ctxt: *mut _xmlXPathContext) {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return;
        }
        // Drop the internal XPathContext.
        if !(*ctxt).extra.is_null() {
            let _ = Box::from_raw((*ctxt).extra as *mut XPathContext);
            (*ctxt).extra = ptr::null_mut();
        }
        // Free the registered-namespace hash (upstream xmlXPathFreeContext:
        // xmlHashFree(ctxt->nsHash, xmlFree) — the payloads are strdup'd URIs).
        if !(*ctxt).nsHash.is_null() {
            xmlHashFree((*ctxt).nsHash, Some(free_ns_uri_payload));
            (*ctxt).nsHash = ptr::null_mut();
        }
        // UPSTREAM-PARITY (xpath.c xmlXPathFreeContext): the lastError fields
        // are heap-owned by the context (raise_xpath_error strdups the
        // expression into str1 and later raises free the previous strings
        // before overwriting). Release them here or every failed evaluation
        // leaks (Phase 16 ASan fuzz finding: 1 B per error raise).
        crate::libxml2::xml::globals::free_error_strings(&(*ctxt).lastError);
        // Free the C ABI context struct.
        xmlFreeImpl(ctxt as *mut c_void);
    })
}

/// Evaluate an XPath expression.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathObjectPtr xmlXPathEvalExpression(const xmlChar *str,
///                                          xmlXPathContextPtr ctxt);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathEvalExpression(
    str_: *const xmlChar,
    ctxt: *mut _xmlXPathContext,
) -> *mut _xmlXPathObject {
    eval_expression(str_, ctxt, true)
}

/// [`xmlXPathEvalExpression`] for a stylesheet's expression, which libxslt
/// compiles on its stylesheet's XPath context: that context has no
/// namespaces, so a prefixed name never streams.
///
/// # Safety
///
/// As for [`xmlXPathEvalExpression`].
pub(crate) unsafe fn xslt_eval_expression(
    str_: *const xmlChar,
    ctxt: *mut _xmlXPathContext,
) -> *mut _xmlXPathObject {
    eval_expression(str_, ctxt, false)
}

/// `xmlXPathEval`: the stream compile resolves prefixes through `ctxt`'s
/// namespaces when `ctxt_namespaces` is set, else through none.
unsafe fn eval_expression(
    str_: *const xmlChar,
    ctxt: *mut _xmlXPathContext,
    ctxt_namespaces: bool,
) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| {
        if str_.is_null() || ctxt.is_null() {
            return ptr::null_mut();
        }
        let expr_str = match CStr::from_ptr(str_ as *const c_char).to_str() {
            Ok(s) => s,
            Err(_) => return ptr::null_mut(),
        };
        let internal = (*ctxt).extra as *mut XPathContext;
        if internal.is_null() {
            return ptr::null_mut();
        }
        let internal = &mut *internal;
        // 2.9.14 xmlXPathEvalExpr: an expression that compiles to a
        // streamable pattern is evaluated by walking the context node's
        // subtree, the result left unsorted.
        let stream_ctxt = if ctxt_namespaces {
            ctxt.cast_const()
        } else {
            ptr::null()
        };
        if let Some(stream) =
            crate::libxml2::xml::xpath::stream::try_stream_compile(stream_ctxt, expr_str)
        {
            return stream_result_object(ctxt, &stream);
        }
        // UPSTREAM-PARITY (xpath.c xmlXPathEvalExpression): the evaluation
        // context node and position come from the C context fields — consumers
        // (lxml XPathElementEvaluator) set xpathCtxt->node per evaluation — so
        // mirror them into the internal context before evaluating. The pre-fix
        // code never did, so relative paths ("a", "./a", "a/@i") evaluated
        // against a NULL context node and returned an empty node-set (Phase 14
        // lxml XPath court).
        //
        // The DOCUMENT must be mirrored too: lxml evaluates an ElementTree's
        // XPath against a temporary "fake" document built by _fakeRootDoc (the
        // tree's node becomes the document root), so an absolute path such as
        // `/c` must resolve against `ctxt->doc`, not the document the context was
        // created with. Without this, `ElementTree(c).xpath('/c')` selected from
        // the real document and returned an empty node-set.
        // Mirror the C context's namespace array too (upstream xmlXPathNsLookup
        // consults ctxt->namespaces/nsNr first). PHP's DOMXPath fills the array
        // with the CONTEXT NODE's in-scope namespaces before evaluating
        // (ext/dom xpath.c php_dom_get_in_scope_ns*), so prefixed tests resolve
        // without an explicit registerNamespace when the document declares them.
        let state = enter_xpath_eval(ctxt, internal);
        // Clear any stale error so a fresh evaluation either succeeds or records
        // its own failure message (the XSLT layer surfaces it verbatim).
        internal.clear_error();

        let result = match crate::libxml2::xml::xpath::evaluate_str(expr_str, internal) {
            Some(mut val) => {
                crate::libxml2::xml::xpath::sort_result(&mut val);
                xpath_to_object(val)
            }
            None => {
                // UPSTREAM-PARITY (xpath.c xmlXPathErrFmt): report the failure
                // through the C context (ctxt->lastError pre-fill + ctxt->error
                // handler with ctxt->userData) so consumers like lxml's
                // _receiveXPathError receive the specific message.
                raise_internal_xpath_error(ctxt, internal, expr_str);
                ptr::null_mut()
            }
        };
        leave_xpath_eval(internal, state);
        result
    })
}

/// The object a streamed evaluation leaves (xmlXPathEval's `valuePop`):
/// its node-set, or NULL with "No result on the stack" when it failed.
///
/// # Safety
///
/// `ctxt` must be a valid context.
pub(crate) unsafe fn stream_result_object(
    ctxt: *mut _xmlXPathContext,
    stream: &crate::libxml2::xml::xpath::stream::StreamExpr,
) -> *mut _xmlXPathObject {
    use crate::libxml2::xml::xpath::stream::{run_stream_eval, StreamOutcome};
    match run_stream_eval(ctxt, stream, false) {
        StreamOutcome::Nodes(nodes) => xpath_to_object(XPathValue::NodeSet(nodes)),
        StreamOutcome::Boolean(b) => xpath_to_object(XPathValue::Boolean(b)),
        StreamOutcome::Failed => {
            xpath_generic_error("xmlXPathCompiledEval: No result on the stack.\n");
            ptr::null_mut()
        }
    }
}

/// Map an internal XPath error message to its upstream `xmlXPathError` code
/// (0-based, xpath.h) and raise it through the C context.
/// The error a function returns to fail the evaluation with no message, as
/// a C XPath function does by setting `ctxt->error` alone (xsltKeyFunction's
/// XPATH_INVALID_ARITY after its own transform error).
pub(crate) const XPATH_FAILED_SILENTLY: &str = "\u{1}failed silently";

pub(crate) unsafe fn raise_internal_xpath_error(
    ctxt: *mut _xmlXPathContext,
    internal: &mut XPathContext,
    expr: &str,
) {
    let (xpath_code, message) = match internal.error.as_deref() {
        Some(XPATH_FAILED_SILENTLY) => return,
        // libxml2 2.9.14 (xpath.c xmlXPathNodeCollectAndTest): the message
        // is the code's own text, without the prefix.
        Some(m) if m.starts_with("Undefined namespace prefix") => {
            (XPATH_UNDEF_PREFIX_ERROR, "Undefined namespace prefix")
        }
        // xmlXPathCompOpEval: `xmlGenericError(xmlGenericErrorContext,
        // "xmlXPathCompOpEval: function %s bound to undefined prefix %s\n")`
        // and `ctxt->error = XPATH_UNDEF_PREFIX_ERROR`, nothing raised.
        Some(m) if m.starts_with("function ") && m.contains(" bound to undefined prefix ") => {
            unsafe { xpath_generic_error(&format!("xmlXPathCompOpEval: {m}\n")) };
            return;
        }
        // xmlXPathCompOpEval: "xmlXPathCompOpEval: function %s not found\n"
        // through xmlGenericError (the local name), then
        // XP_ERROR0(XPATH_UNKNOWN_FUNC_ERROR), "Unregistered function".
        Some(m) if m.starts_with("Unregistered function") => {
            if let Some(name) = m.strip_prefix("Unregistered function: ") {
                let local = name.rsplit_once(':').map_or(name, |(_, l)| l);
                unsafe {
                    xpath_generic_error(&format!(
                        "xmlXPathCompOpEval: function {local} not found\n"
                    ));
                }
            }
            (XPATH_UNKNOWN_FUNC_ERROR, "Unregistered function")
        }
        // XPATH_OP_VARIABLE: "xmlXPathCompOpEval: variable %s bound to
        // undefined prefix %s\n" through xmlGenericError and
        // XPATH_UNDEF_PREFIX_ERROR, nothing raised.
        Some(m) if m.starts_with("variable ") && m.contains(" bound to undefined prefix ") => {
            unsafe { xpath_generic_error(&format!("xmlXPathCompOpEval: {m}\n")) };
            return;
        }
        Some(m) if m.starts_with("Undefined variable") => {
            (XPATH_UNDEF_VARIABLE_ERROR, "Undefined variable")
        }
        // UPSTREAM-PARITY (xpath.c XPATH_RECURSION_LIMIT_EXCEEDED — the
        // compile recursion budget, e.g. a 500th nested '(' group): the
        // oracle reports "XPath error : Recursion limit exceeded" (verified
        // against xmllint 2.15.3).
        Some(m) if m == "Recursion limit exceeded" => (XPATH_RECURSION_LIMIT_EXCEEDED, m),
        // UPSTREAM-PARITY (xpath.c xmlXPathCompPredicate): the predicate
        // sub-expression parsed but the closing `]` is missing/foreign, so
        // upstream raises XPATH_INVALID_PREDICATE_ERROR ("Invalid predicate").
        Some(m) if m == "Invalid predicate" => (XPATH_INVALID_PREDICATE_ERROR, m),
        // UPSTREAM-PARITY (xpath.c XPATH_INVALID_TYPE — FilterExpr
        // '/'-paths and unions over non-node-sets, e.g. `1/b`): the oracle
        // reports "XPath error : Invalid type" (verified against xmllint
        // 2.15.3).
        Some(m) if m == "Invalid type" => (XPATH_INVALID_TYPE, m),
        Some(m) if m == "Stack usage error" => (crate::libxml2::abi::types::XPATH_STACK_ERROR, m),
        // 2.9.14 xmlXPathLastFunction / xmlXPathPositionFunction on a context
        // without a list (contextSize or proximityPosition below 0).
        Some(m) if m == "Invalid context size" => (XPATH_INVALID_CTXT_SIZE, m),
        Some(m) if m == "Invalid context position" => (XPATH_INVALID_CTXT_POSITION, m),
        Some(m) => (XPATH_EXPR_ERROR, m),
        None => {
            internal.set_error("Invalid expression");
            (XPATH_EXPR_ERROR, "Invalid expression")
        }
    };
    unsafe { raise_xpath_error(ctxt, xpath_code, message, expr) }
}

/// libxml2's `xmlGenericError(xmlGenericErrorContext, "%s", msg)`: the
/// generic handler (the default one writes to the context's stream, or
/// stderr) gets the text as it is.
///
/// # SAFETY
///
/// The installed generic handler, if any, is a live C callback.
pub(crate) unsafe fn xpath_generic_error(msg: &str) {
    use crate::libxml2::xml::globals;
    #[cfg(test)]
    if crate::libxml2::xslt::errors::captured(msg.as_bytes()) {
        return;
    }
    let handler = globals::get_generic_error_func()
        .or_else(crate::libxml2::abi::data_globals::default_generic_error_func);
    match handler {
        Some(f) => {
            let cmsg = CString::new(msg).unwrap_or_default();
            unsafe {
                crate::libxml2::xml::errors::call_generic_handler(
                    f,
                    globals::get_generic_error_ctx(),
                    cmsg.as_ptr(),
                );
            }
        }
        None => {
            let _ = unsafe { libc::write(2, msg.as_ptr().cast(), msg.len()) };
        }
    }
}

/// The internal context's evaluation state, saved by [`enter_xpath_eval`]
/// and put back by [`leave_xpath_eval`].
///
/// UPSTREAM-PARITY (xpath.c xmlXPathEvalExpression, xmlXPathNsLookup): the
/// C context's node, position, size and `namespaces[0..nsNr]` array belong to
/// one evaluation; the array is consulted before `nsHash` but never merged
/// into it. A PHP callback of a DOMXPath evaluation that runs a second query
/// on the same context (ext/dom xpath.c restores `node`, `namespaces` and
/// `nsNr` afterwards) must find the outer evaluation's state intact, and a
/// later query must not see an earlier one's in-scope prefixes.
pub(crate) struct XPathEvalState {
    document: *mut _xmlDoc,
    context_node: *mut _xmlNode,
    context_list: Vec<*mut _xmlNode>,
    context_position: c_int,
    context_size: c_int,
    proximity_position: c_int,
    /// Each prefix the namespace array overlaid: its previous binding and
    /// the URI the overlay gave it.
    overlay: Vec<(String, Option<String>, String)>,
}

/// Save `internal`'s evaluation state, then mirror the C context's document,
/// node, position, size and namespace array into it.
///
/// # Safety
///
/// - `ctxt` must be a valid `_xmlXPathContext`; `internal` its internal
///   Rust context (may be shared).
pub(crate) unsafe fn enter_xpath_eval(
    ctxt: *mut _xmlXPathContext,
    internal: &mut XPathContext,
) -> XPathEvalState {
    let mut state = XPathEvalState {
        document: internal.document,
        context_node: internal.context_node,
        context_list: core::mem::take(&mut internal.context_list),
        context_position: internal.context_position,
        context_size: internal.context_size,
        proximity_position: internal.proximity_position,
        overlay: Vec::new(),
    };
    unsafe {
        internal.document = (*ctxt).doc;
        internal.set_context_node((*ctxt).node);
        internal.context_position = (*ctxt).proximityPosition;
        internal.context_size = (*ctxt).contextSize;
        internal.proximity_position = (*ctxt).proximityPosition;
        let tab = (*ctxt).namespaces;
        let count = usize::try_from((*ctxt).nsNr).unwrap_or(0);
        if tab.is_null() {
            return state;
        }
        for i in 0..count {
            let ns = *tab.add(i);
            if ns.is_null() || (*ns).prefix.is_null() || (*ns).href.is_null() {
                continue;
            }
            let prefix = String::from_utf8_lossy(CStr::from_ptr((*ns).prefix.cast()).to_bytes())
                .into_owned();
            // xmlXPathNsLookup returns the first entry with the prefix.
            if state.overlay.iter().any(|(p, _, _)| *p == prefix) {
                continue;
            }
            let href =
                String::from_utf8_lossy(CStr::from_ptr((*ns).href.cast()).to_bytes()).into_owned();
            let previous = internal.namespaces.insert(prefix.clone(), href.clone());
            state.overlay.push((prefix, previous, href));
        }
    }
    state
}

/// Put back the evaluation state [`enter_xpath_eval`] saved. A prefix the
/// overlay bound is restored only if the evaluation did not register it
/// again itself (xmlXPathRegisterNs from a callback keeps its effect).
pub(crate) fn leave_xpath_eval(internal: &mut XPathContext, state: XPathEvalState) {
    internal.document = state.document;
    internal.context_node = state.context_node;
    internal.context_list = state.context_list;
    internal.context_position = state.context_position;
    internal.context_size = state.context_size;
    internal.proximity_position = state.proximity_position;
    for (prefix, previous, href) in state.overlay.into_iter().rev() {
        if internal.namespaces.get(&prefix) != Some(&href) {
            continue;
        }
        match previous {
            Some(uri) => {
                internal.namespaces.insert(prefix, uri);
            }
            None => {
                internal.namespaces.remove(&prefix);
            }
        }
    }
}

/// UPSTREAM-PARITY (xpath.c `xmlXPathErrFmt` -> error.c `xmlVRaiseError`):
/// deliver an XPath compile/eval failure to the C context. Pre-fills
/// `ctxt->lastError` (domain/code/level, the expression as `str1`, `int1` =
/// 0) exactly like upstream's message-less pre-fill, then raises through the
/// shared streamed path: TLS-global storage + dispatch to `ctxt->error`
/// (with `ctxt->userData`), the global structured handler, or the generic
/// channel (`xmlFormatError` "XPath error : ..." fragments).
///
/// `code` is the 0-based `xmlXPathError` value (candidate `XPATH_*_ERROR`
/// constants); the delivered structured code is offset by
/// `XML_XPATH_EXPRESSION_OK` (1200) like upstream.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xmlXPathContext`.
pub(crate) unsafe fn raise_xpath_error(
    ctxt: *mut _xmlXPathContext,
    code: c_int,
    message: &str,
    expr: &str,
) {
    unsafe {
        use crate::libxml2::xml::errors::{raise_error_streamed, GenericDelivery};
        use crate::libxml2::xml::globals;

        // Upstream xmlXPathErr / xmlXPathErrFmt always format with a
        // trailing newline ("%s\n"); lxml's _LogEntry.message strips one.
        let msg_c = CString::new(format!("{}\n", message)).unwrap_or_default();
        let expr_c = CString::new(expr).unwrap_or_default();
        let xerr_code = code + XML_XPATH_EXPRESSION_OK;

        // Upstream pre-fill of ctxt->lastError (xmlXPathErrFmt): domain,
        // code, level, str1 = strdup(base), int1 = cur - base. The message
        // stays NULL here; xmlVRaiseError writes it into the TLS global.
        globals::free_error_strings(&(*ctxt).lastError);
        let pre = _xmlError {
            domain: XML_FROM_XPATH,
            code: xerr_code,
            message: ptr::null_mut(),
            level: xmlErrorLevel::XML_ERR_ERROR as c_int,
            file: ptr::null_mut(),
            line: 0,
            str1: xmlMemStrdupImpl(expr_c.as_ptr()) as *mut c_char,
            str2: ptr::null_mut(),
            str3: ptr::null_mut(),
            int1: 0,
            int2: 0,
            ctxt: ctxt as *mut c_void,
            node: (*ctxt).debugNode as *mut c_void,
        };
        ptr::write(&mut (*ctxt).lastError, pre);

        // Cross-DSO channel routing: the whole-archive facade layout embeds a
        // per-DSO copy of libxml2's TLS error slots, so PHP's
        // xmlSetGenericErrorFunc (registered in the core) is invisible to the
        // XSLT engine running inside the libxslt facade. Upstream consumers
        // register on the xsltGenericError channel for transform-time
        // messages (php's ext/xsl MINIT), and that static IS shared with the
        // engine — when a real (non-default) handler is installed there,
        // deliver the XPath diagnostic through it exactly like the XSLT error
        // channel does (xsltproc leaves the default installed and is
        // unaffected).
        let xslt_bound = {
            let extra = (*ctxt).extra;
            if extra.is_null() || !crate::libxml2::xml::xpath::context::has_signature(extra) {
                false
            } else {
                let internal: *mut crate::libxml2::xml::xpath::context::XPathContext =
                    extra as *mut crate::libxml2::xml::xpath::context::XPathContext;
                !(*internal).func_lookup_data.is_null()
            }
        };
        let xslt_global = crate::libxml2::abi::data_globals::xsltGenericError;
        let xslt_default = crate::libxml2::abi::data_globals::xslt_default_generic_error_func()
            .map_or(ptr::null(), |d| d as *const ());
        if xslt_bound {
            if let Some(g) = xslt_global {
                if g as *const () != xslt_default {
                    // SAFETY: the channel is a variadic C callback
                    // (upstream xmlGenericErrorFunc ABI); the xslt handler
                    // special-cases the "%s" format (php xsl_libxslt_error
                    // _handler).
                    let hv: unsafe extern "C" fn(*mut c_void, *const c_char, ...) =
                        core::mem::transmute(g);
                    hv(
                        crate::libxml2::abi::data_globals::xsltGenericErrorContext,
                        c"%s".as_ptr() as *const c_char,
                        msg_c.as_ptr() as *const c_char,
                    );
                    return;
                }
            }
        }

        // UPSTREAM-PARITY (error.c xmlVRaiseError channel selection): the
        // XPath raise passes the message VERBATIM to the generic channel —
        // `channel(data, "%s", to->message)` — EXCEPT when that channel IS
        // the default handler (xmlGenericErrorDefaultFunc / xmlParserError &co),
        // which routes through xmlFormatError's fragment stream and prefixes
        // "XPath error : " (verified against the 2.15.3 oracle: no-handler
        // C caller sees "XPath error : Invalid type"). PHP installs a custom
        // generic handler and must keep receiving the text alone
        // (ext/simplexml 008: "Invalid expression", not "XPath error :
        // Invalid expression"). The pre-fix delivery classified the INSTALLED
        // default func as a custom channel, so handler-less callers (xmllint,
        // plain C) saw the bare message instead of the formatted stream.
        let delivery = match globals::get_generic_error_func() {
            Some(f)
                if crate::libxml2::abi::data_globals::default_generic_error_func()
                    .map_or(false, |d| d as usize == f as usize) =>
            {
                GenericDelivery::Stream
            }
            Some(f) => GenericDelivery::Custom(f, globals::get_generic_error_ctx()),
            None => GenericDelivery::Stream,
        };

        raise_error_streamed(
            ctxt as *mut c_void,
            XML_FROM_XPATH,
            xerr_code,
            xmlErrorLevel::XML_ERR_ERROR as c_int,
            ptr::null_mut(),
            0,
            0,
            expr_c.as_ptr(),
            ptr::null_mut(),
            ptr::null_mut(),
            0,
            msg_c.as_ptr(),
            None,
            None,
            delivery,
            None,
        );
    }
}

/// Evaluate an XPath expression (simplified alias).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathObjectPtr xmlXPathEval(const xmlChar *str, xmlXPathContextPtr ctxt);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathEval(
    str_: *const xmlChar,
    ctxt: *mut _xmlXPathContext,
) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| xmlXPathEvalExpression(str_, ctxt))
}

/// Free an XPath object.
///
/// Releases the internal members (string buffer or node-set) and then frees
/// the object struct itself.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlXPathFreeObject(xmlXPathObjectPtr obj);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathFreeObject(obj: *mut _xmlXPathObject) {
    crate::libxml2::c_heap(|| {
        if obj.is_null() {
            return;
        }
        let typ = (*obj).type_;
        // Free string storage.
        if typ == xmlXPathObjectType::XPATH_STRING as c_int && !(*obj).stringval.is_null() {
            xmlFreeImpl((*obj).stringval as *mut c_void);
            (*obj).stringval = ptr::null_mut();
        }
        // Free node-set storage.
        if typ == xmlXPathObjectType::XPATH_NODESET as c_int {
            let ns = (*obj).nodesetval as *mut _xmlNodeSet;
            if !ns.is_null() {
                if !(*ns).nodeTab.is_null() {
                    xmlFreeImpl((*ns).nodeTab as *mut c_void);
                }
                xmlFreeImpl(ns as *mut c_void);
            }
            (*obj).nodesetval = ptr::null_mut();
        }
        xmlFreeImpl(obj as *mut c_void);
    })
}

/// Copy an XPath object (deep copy).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathObjectPtr xmlXPathObjectCopy(xmlXPathObjectPtr val);
/// ```
///
/// Oracle behavior: returns a newly allocated object with the same type
/// and value. Node-sets are copied element-by-element; strings are
/// duplicated; numbers and booleans are copied by value.
#[no_mangle]
pub unsafe extern "C" fn xmlXPathObjectCopy(val: *mut _xmlXPathObject) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| {
        if val.is_null() {
            return ptr::null_mut();
        }
        let typ = (*val).type_;
        let obj = xmlMallocZero(size_of::<_xmlXPathObject>()) as *mut _xmlXPathObject;
        if obj.is_null() {
            return ptr::null_mut();
        }
        (*obj).type_ = typ;
        if typ == xmlXPathObjectType::XPATH_NODESET as c_int {
            let src_ns = (*val).nodesetval as *mut _xmlNodeSet;
            if !src_ns.is_null() {
                let nr = (*src_ns).nodeNr;
                let ns = xmlMallocZero(size_of::<_xmlNodeSet>()) as *mut _xmlNodeSet;
                if ns.is_null() {
                    xmlFreeImpl(obj as *mut c_void);
                    return ptr::null_mut();
                }
                (*ns).nodeNr = nr;
                (*ns).nodeMax = nr;
                if nr > 0 && !(*src_ns).nodeTab.is_null() {
                    let tab = xmlMallocImpl((nr as usize) * core::mem::size_of::<*mut _xmlNode>())
                        as *mut *mut _xmlNode;
                    if tab.is_null() {
                        xmlFreeImpl(ns as *mut c_void);
                        xmlFreeImpl(obj as *mut c_void);
                        return ptr::null_mut();
                    }
                    ptr::copy_nonoverlapping((*src_ns).nodeTab, tab, nr as usize);
                    (*ns).nodeTab = tab;
                } else {
                    (*ns).nodeTab = ptr::null_mut();
                }
                (*obj).nodesetval = ns as *mut c_void;
            }
        } else if typ == xmlXPathObjectType::XPATH_BOOLEAN as c_int {
            (*obj).boolval = (*val).boolval;
        } else if typ == xmlXPathObjectType::XPATH_NUMBER as c_int {
            (*obj).floatval = (*val).floatval;
        } else if typ == xmlXPathObjectType::XPATH_STRING as c_int {
            let src = (*val).stringval;
            if !src.is_null() {
                let len = libc::strlen(src as *const libc::c_char);
                let buf = xmlMallocImpl(len + 1) as *mut xmlChar;
                if !buf.is_null() {
                    ptr::copy_nonoverlapping(src, buf, len);
                    *buf.add(len) = 0;
                }
                (*obj).stringval = buf;
            }
        }
        obj
    })
}

/// Cast an XPath object to its string value.
///
/// Returns a newly allocated string (caller frees with `xmlFree`).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlXPathCastToString(xmlXPathObjectPtr val);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathCastToString(val: *mut _xmlXPathObject) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if val.is_null() {
            return ptr::null_mut();
        }
        let typ = (*val).type_;
        let mut result: Vec<u8> = Vec::new();
        if typ == xmlXPathObjectType::XPATH_STRING as c_int {
            if !(*val).stringval.is_null() {
                let len = libc::strlen((*val).stringval as *const libc::c_char);
                result.extend_from_slice(core::slice::from_raw_parts((*val).stringval, len));
            }
        } else if typ == xmlXPathObjectType::XPATH_NUMBER as c_int {
            // Number → string conversion per XPath 1.0 §4.2:
            // - NaN → "NaN"
            // - +0/-0 → "0"
            // - infinity → "Infinity" / "-Infinity"
            // - integer → decimal representation without exponent
            let n = (*val).floatval;
            result.extend_from_slice(xml_number_to_string(n).as_bytes());
        } else if typ == xmlXPathObjectType::XPATH_BOOLEAN as c_int {
            result.extend_from_slice(if (*val).boolval != 0 {
                b"true"
            } else {
                b"false"
            });
        } else if typ == xmlXPathObjectType::XPATH_NODESET as c_int {
            // String value of a node-set is the string value of the first node
            // in document order (or empty if empty).
            let ns = (*val).nodesetval as *mut _xmlNodeSet;
            if !ns.is_null() && (*ns).nodeNr > 0 && !(*ns).nodeTab.is_null() {
                let node = *(*ns).nodeTab;
                if !node.is_null() {
                    let content = crate::libxml2::xml::tree::node_get_content(node);
                    if !content.is_null() {
                        let len = libc::strlen(content as *const libc::c_char);
                        result.extend_from_slice(core::slice::from_raw_parts(content, len));
                        xmlFreeImpl(content as *mut c_void);
                    }
                }
            }
        }
        // Allocate the C string.
        let buf = xmlMallocImpl(result.len() + 1) as *mut xmlChar;
        if buf.is_null() {
            return ptr::null_mut();
        }
        if !result.is_empty() {
            ptr::copy_nonoverlapping(result.as_ptr(), buf, result.len());
        }
        *buf.add(result.len()) = 0;
        buf
    })
}

/// Convert an XPath number to its string representation (XPath 1.0 §4.2).
///
/// Canonical implementation lives in `crate::libxml2::xml::xpath::types::number_to_string`
/// (a port of upstream `xmlXPathCastNumberToString` / `xmlXPathFormatNumber`,
/// R-000166); this ABI helper delegates so every number→string conversion
/// shares exactly one oracle-verified code path.
pub fn xml_number_to_string(n: f64) -> String {
    crate::libxml2::xml::xpath::types::number_to_string(n)
}

/// Port of upstream xpath.c `xmlXPathStringEvalNumber` (R-000166): see
/// `crate::libxml2::xml::xpath::types::string_bytes_to_number` — the oracle
/// accumulates digits directly, caps the fraction at MAX_FRAC=20 digits
/// after any leading zeros, applies the exponent with `pow(10.0, exp)`
/// (underflowing to 0 below the smallest subnormal), accepts XML whitespace
/// around the number, and returns NaN for anything else — including a
/// leading '+'.
fn xpath_string_eval_number(bytes: &[u8]) -> f64 {
    crate::libxml2::xml::xpath::types::string_bytes_to_number(bytes)
}

/// Cast a C string to a number per XPath 1.0 §4.2 conversion rules.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// double xmlXPathCastStringToNumber(const xmlChar *val);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathCastStringToNumber(val: *const xmlChar) -> f64 {
    crate::libxml2::c_heap(|| {
        if val.is_null() {
            return f64::NAN;
        }
        let len = libc::strlen(val as *const libc::c_char);
        let bytes = core::slice::from_raw_parts(val, len);
        xpath_string_eval_number(bytes)
    })
}

/// Compare two nodes in document order.
///
/// UPSTREAM-PARITY (xpath.c `xmlXPathCmpNodes`): returns **1** when
/// `node1` precedes `node2` in document order, **-1** when `node1` follows
/// `node2`, 0 for the same node, and -2 for NULL or cross-document
/// comparisons. The sign convention was verified against the system oracle
/// (libxml2 2.15.3): `xmlXPathCmpNodes(book1, book2)` returns 1.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlXPathCmpNodes(xmlNodePtr node1, xmlNodePtr node2);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathCmpNodes(node1: *mut _xmlNode, node2: *mut _xmlNode) -> c_int {
    crate::libxml2::c_heap(|| {
        if node1.is_null() || node2.is_null() {
            return -2;
        }
        if node1 == node2 {
            return 0;
        }
        // Build ancestor chains.
        let mut chain1: Vec<*mut _xmlNode> = Vec::new();
        let mut chain2: Vec<*mut _xmlNode> = Vec::new();
        let mut n = node1;
        while !n.is_null() {
            chain1.push(n);
            n = (*n).parent;
        }
        let mut n = node2;
        while !n.is_null() {
            chain2.push(n);
            n = (*n).parent;
        }
        // Distinct documents (or entities) case.
        if chain1[chain1.len() - 1] != chain2[chain2.len() - 1] {
            return -2;
        }
        // Find the nearest common ancestor.
        let mut i = chain1.len();
        let mut j = chain2.len();
        while i > 0 && j > 0 && chain1[i - 1] == chain2[j - 1] {
            i -= 1;
            j -= 1;
        }
        // node1 is an ancestor of node2 -> node1 precedes it -> 1.
        if i == 0 {
            return 1;
        }
        // node2 is an ancestor of node1 -> node1 follows it -> -1.
        if j == 0 {
            return -1;
        }
        // Compare sibling order at the divergence point.
        let mut a = chain1[i - 1];
        let mut b = chain2[j - 1];
        // Climb to the same level.
        while !a.is_null() && !b.is_null() {
            let pa = (*a).parent;
            let pb = (*b).parent;
            if pa == pb {
                break;
            }
            a = pa;
            b = pb;
        }
        // Walk forward from the first child of the common parent.
        let parent = (*a).parent;
        let mut child = if parent.is_null() {
            ptr::null_mut()
        } else {
            (*parent).children
        };
        while !child.is_null() {
            if child == a {
                return 1; // a precedes b
            }
            if child == b {
                return -1; // b precedes a
            }
            child = (*child).next;
        }
        0
    })
}

/// Create a node-set from a range of an existing node-set.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodeSetPtr xmlXPathNodeSetCreate(xmlNodePtr val);
/// ```
///
/// With a null `val`, creates an empty node-set.
#[no_mangle]
pub unsafe extern "C" fn xmlXPathNodeSetCreate(val: *mut _xmlNode) -> *mut _xmlNodeSet {
    crate::libxml2::c_heap(|| {
        let ns = xmlMallocZero(size_of::<_xmlNodeSet>()) as *mut _xmlNodeSet;
        if ns.is_null() {
            return ptr::null_mut();
        }
        if val.is_null() {
            return ns;
        }
        let tab = xmlMallocImpl(core::mem::size_of::<*mut _xmlNode>()) as *mut *mut _xmlNode;
        if tab.is_null() {
            xmlFreeImpl(ns as *mut c_void);
            return ptr::null_mut();
        }
        *tab = val;
        (*ns).nodeTab = tab;
        (*ns).nodeNr = 1;
        (*ns).nodeMax = 1;
        ns
    })
}

/// Free a node-set allocated by `xmlXPathNodeSetCreate` or a node-set
/// builder in this library.
///
/// Frees the node-set structure and its node table; the nodes themselves
/// are owned by their document and are not freed.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlXPathFreeNodeSet(xmlNodeSetPtr ns);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathFreeNodeSet(ns: *mut _xmlNodeSet) {
    crate::libxml2::c_heap(|| {
        if ns.is_null() {
            return;
        }
        if !(*ns).nodeTab.is_null() {
            xmlFreeImpl((*ns).nodeTab as *mut c_void);
            (*ns).nodeTab = ptr::null_mut();
        }
        (*ns).nodeNr = 0;
        (*ns).nodeMax = 0;
        xmlFreeImpl(ns as *mut c_void);
    })
}

/// Compile `expr_str` and store it in the compiled-expression registry,
/// returning the opaque key (or the parse error without raising — the caller
/// decides delivery).
pub(crate) fn xpath_compile_store(
    expr_str: &str,
) -> Result<*mut c_void, crate::libxml2::xml::xpath::parser::ParseError> {
    xpath_compile_store_flags(expr_str, false)
}

/// [`xpath_compile_store`] for a context with `XML_XPATH_NOVAR` set when
/// `novar` is true.
pub(crate) fn xpath_compile_store_flags(
    expr_str: &str,
    novar: bool,
) -> Result<*mut c_void, crate::libxml2::xml::xpath::parser::ParseError> {
    // SAFETY: a NULL context.
    unsafe { xpath_compile_store_ctxt(ptr::null(), expr_str, novar) }
}

/// [`xpath_compile_store_flags`] as `xmlXPathCtxtCompile` does it for
/// `ctxt`: 2.9.14 first tries the expression as a streamable pattern,
/// whose prefixes resolve through `ctxt`'s namespaces.
///
/// # Safety
///
/// `ctxt` must be NULL or a valid context.
pub(crate) unsafe fn xpath_compile_store_ctxt(
    ctxt: *const _xmlXPathContext,
    expr_str: &str,
    novar: bool,
) -> Result<*mut c_void, crate::libxml2::xml::xpath::parser::ParseError> {
    if let Some(stream) = crate::libxml2::xml::xpath::stream::try_stream_compile(ctxt, expr_str) {
        let key = next_compiled_key();
        STREAM_EXPRS.lock().insert(key, stream);
        return Ok(key as *mut c_void);
    }
    match crate::libxml2::xml::xpath::compile_result_flags(expr_str, novar) {
        Ok(compiled) => {
            let key = next_compiled_key();
            COMPILED_EXPRS.lock().insert(key, Box::new(compiled));
            Ok(key as *mut c_void)
        }
        Err(e) => Err(e),
    }
}

/// Compile an XPath expression.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathCompExprPtr xmlXPathCompile(const xmlChar *str);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathCompile(str_: *const xmlChar) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        if str_.is_null() {
            return ptr::null_mut();
        }
        let expr_str = match CStr::from_ptr(str_ as *const c_char).to_str() {
            Ok(s) => s,
            Err(_) => return ptr::null_mut(),
        };

        match xpath_compile_store(expr_str) {
            Ok(key) => key,
            Err(e) => {
                // UPSTREAM-PARITY (xpath.c xmlXPathErrFmt): a failed compile
                // reports "XPath error : Invalid expression\n" plus the
                // expression and a caret at the error offset through the generic
                // channel (HOSTILE-FAILURE F3). The structured code is
                // 1200-based like upstream `code + XML_XPATH_EXPRESSION_OK`.
                let (msg_text, code) = if e.error_code
                    == crate::libxml2::abi::types::XPATH_INVALID_PREDICATE_ERROR
                {
                    (
                        "Invalid predicate\n",
                        crate::libxml2::abi::types::XPATH_INVALID_PREDICATE_ERROR,
                    )
                } else if e.error_code == crate::libxml2::abi::types::XPATH_RECURSION_LIMIT_EXCEEDED
                {
                    (
                        "Recursion limit exceeded\n",
                        crate::libxml2::abi::types::XPATH_RECURSION_LIMIT_EXCEEDED,
                    )
                } else {
                    (
                        "Invalid expression\n",
                        crate::libxml2::abi::types::XPATH_EXPR_ERROR,
                    )
                };
                let msg_cstr = std::ffi::CString::new(msg_text).unwrap_or_default();
                let expr_cstr = std::ffi::CString::new(expr_str).unwrap_or_default();
                let off = e.pos;
                let window = if off < 100 && off < expr_str.len() {
                    Some((expr_str.as_bytes(), off))
                } else {
                    None
                };
                unsafe {
                    crate::libxml2::xml::errors::raise_error_streamed(
                        ptr::null_mut(),
                        crate::libxml2::abi::types::XML_FROM_XPATH,
                        code + crate::libxml2::abi::types::XML_XPATH_EXPRESSION_OK,
                        crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_ERROR as c_int,
                        ptr::null(),
                        0,
                        0,
                        expr_cstr.as_ptr(),
                        ptr::null(),
                        ptr::null(),
                        off as c_int,
                        msg_cstr.as_ptr(),
                        window,
                        None,
                        crate::libxml2::xml::errors::GenericDelivery::Stream,
                        None,
                    );
                }
                ptr::null_mut()
            }
        }
    })
}

/// Free a compiled XPath expression.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlXPathFreeCompExpr(xmlXPathCompExprPtr comp);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathFreeCompExpr(comp: *mut c_void) {
    crate::libxml2::c_heap(|| {
        if comp.is_null() {
            return;
        }
        let key = comp as u64;
        if COMPILED_EXPRS.lock().remove(&key).is_none() {
            drop(STREAM_EXPRS.lock().remove(&key));
        }
    })
}

/// Register an XPath namespace.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlXPathRegisterNs(xmlXPathContextPtr ctxt,
///                        const xmlChar *prefix, const xmlChar *ns_uri);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathRegisterNs(
    ctxt: *mut _xmlXPathContext,
    prefix: *const xmlChar,
    ns_uri: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() || prefix.is_null() || ns_uri.is_null() {
            return -1;
        }
        let internal = (*ctxt).extra as *mut XPathContext;
        if internal.is_null() {
            return -1;
        }
        let internal = &mut *internal;

        let prefix_str = match CStr::from_ptr(prefix as *const c_char).to_str() {
            Ok(s) => s,
            Err(_) => return -1,
        };
        let uri_str = match CStr::from_ptr(ns_uri as *const c_char).to_str() {
            Ok(s) => s,
            Err(_) => return -1,
        };

        internal.register_namespace(prefix_str, uri_str);

        // UPSTREAM-PARITY (xpath.c xmlXPathRegisterNs): the C context's nsHash
        // is a REAL xmlHashTable keyed by prefix with a strdup'd URI payload —
        // C consumers (lxml registerExsltFunctions) call xmlHashScan and
        // xmlHashLookup on it, so it must be an xmlHashTable, not a Rust map.
        // (R-00019x: the pre-fix nsHash held a Box<HashMap<..>>; lxml's
        // xmlHashScan interpreted the HashMap as an xmlHashTable and crashed on
        // its internal layout.)
        if (*ctxt).nsHash.is_null() {
            (*ctxt).nsHash = xmlHashCreate(10);
        }
        if !(*ctxt).nsHash.is_null() {
            let uri_dup = crate::libxml2::xml::string::xml_strdup(ns_uri);
            let rc = xmlHashAddEntry((*ctxt).nsHash, prefix, uri_dup as *mut c_void);
            if rc != 0 {
                // Duplicate prefix: upstream keeps the first mapping (and leaks
                // the new strdup'd URI); the candidate frees the unused copy.
                crate::libxml2::abi::allocator::xmlFreeImpl(uri_dup as *mut c_void);
            }
        }
        0
    })
}

/// Register an XPath function.
///
/// The C function pointer is stored in a side table keyed by the context.
/// A Rust-side stub is registered in the internal context so that the Rust
/// evaluator is aware of the function; however, calling the C function
/// directly from the Rust evaluator is not yet supported.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlXPathRegisterFunc(xmlXPathContextPtr ctxt,
///                          const xmlChar *name, xmlXPathFunction f);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathRegisterFunc(
    ctxt: *mut _xmlXPathContext,
    name: *const xmlChar,
    f: Option<unsafe extern "C" fn(*mut c_void, c_int)>,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() || name.is_null() {
            return -1;
        }
        let internal = (*ctxt).extra as *mut XPathContext;
        if internal.is_null() {
            return -1;
        }
        let internal = &mut *internal;

        let name_str = match CStr::from_ptr(name as *const c_char).to_str() {
            Ok(s) => s,
            Err(_) => return -1,
        };

        if let Some(func) = f {
            // Store the C function pointer in the side table.
            let key = (SendSyncPtr((*ctxt).extra), name_str.to_string());
            C_FUNCTIONS.lock().insert(key, func);
            // Register a Rust closure that bridges to the C function through a
            // synthesized xmlXPathParserContext (upstream function-call ABI).
            let c_ctxt = SendSyncPtr(ctxt as *mut c_void);
            let name_owned = name_str.to_string();
            internal.register_function(name_str, c_func_bridge_closure(c_ctxt, name_owned));
        }
        0
    })
}

/// Register an XPath function with namespace.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlXPathRegisterFuncNS(xmlXPathContextPtr ctxt,
///                            const xmlChar *name, const xmlChar *ns_uri,
///                            xmlXPathFunction f);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathRegisterFuncNS(
    ctxt: *mut _xmlXPathContext,
    name: *const xmlChar,
    ns_uri: *const xmlChar,
    f: Option<unsafe extern "C" fn(*mut c_void, c_int)>,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() || name.is_null() {
            return -1;
        }
        let internal = (*ctxt).extra as *mut XPathContext;
        if internal.is_null() {
            return -1;
        }
        let internal = &mut *internal;

        let name_str = match CStr::from_ptr(name as *const c_char).to_str() {
            Ok(s) => s,
            Err(_) => return -1,
        };
        let ns_str = if ns_uri.is_null() {
            String::new()
        } else {
            match CStr::from_ptr(ns_uri as *const c_char).to_str() {
                Ok(s) => s.to_string(),
                Err(_) => return -1,
            }
        };

        // Use "{ns}:" prefix as part of the key to keep functions unique.
        let qualified = if ns_str.is_empty() {
            name_str.to_string()
        } else {
            format!("{{{}}}{}", ns_str, name_str)
        };

        if let Some(func) = f {
            let key = (SendSyncPtr((*ctxt).extra), qualified.clone());
            C_FUNCTIONS.lock().insert(key, func);
            let c_ctxt = SendSyncPtr(ctxt as *mut c_void);
            let qualified_owned = qualified.clone();
            internal.register_function(&qualified, c_func_bridge_closure(c_ctxt, qualified_owned));
        }
        0
    })
}

/// Register an XPath variable.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlXPathRegisterVariable(xmlXPathContextPtr ctxt,
///                              const xmlChar *name, xmlXPathObjectPtr value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathRegisterVariable(
    ctxt: *mut _xmlXPathContext,
    name: *const xmlChar,
    value: *mut _xmlXPathObject,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() || name.is_null() {
            return -1;
        }
        let internal = (*ctxt).extra as *mut XPathContext;
        if internal.is_null() {
            return -1;
        }
        let internal = &mut *internal;

        let name_str = match CStr::from_ptr(name as *const c_char).to_str() {
            Ok(s) => s,
            Err(_) => return -1,
        };

        // UPSTREAM-PARITY (xpath.c xmlXPathRegisterVariable): a NULL value removes
        // the binding; otherwise it replaces any existing one. No shadow stack.
        if value.is_null() {
            internal.remove_variable(name_str);
            return 0;
        }
        let xpath_val = object_to_xpathvalue(value);
        internal.set_variable(name_str, xpath_val);
        0
    })
}

/// Create an XPath object wrapping a single node in a node-set.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathObjectPtr xmlXPathNewNodeSet(xmlNodePtr val);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathNewNodeSet(val: *mut _xmlNode) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| {
        let ns = if val.is_null() {
            NodeSet::new()
        } else {
            NodeSet::singleton(val)
        };
        xpath_to_object(XPathValue::NodeSet(ns))
    })
}

/// Create an XPath object from a C string value.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathObjectPtr xmlXPathNewCString(const xmlChar *val);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPathNewCString(val: *const xmlChar) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| {
        if val.is_null() {
            return xpath_to_object(XPathValue::String(String::new()));
        }
        let s = match CStr::from_ptr(val as *const c_char).to_str() {
            Ok(s) => s.to_string(),
            Err(_) => return ptr::null_mut(),
        };
        xpath_to_object(XPathValue::String(s))
    })
}

/// Create an XPath number object.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathObjectPtr xmlXPathNewFloat(double val);
/// ```
#[no_mangle]
pub extern "C" fn xmlXPathNewFloat(val: f64) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| unsafe { xpath_to_object(XPathValue::Number(val)) })
}

/// Create an XPath boolean object.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathObjectPtr xmlXPathNewBoolean(int val);
/// ```
#[no_mangle]
pub extern "C" fn xmlXPathNewBoolean(val: c_int) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| unsafe { xpath_to_object(XPathValue::Boolean(val != 0)) })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 14.5. XPointer
// ═══════════════════════════════════════════════════════════════════════════════

/// Evaluate an XPointer expression.
///
/// Delegates to the xpointer module.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlXPtrEval(const xmlChar *expr, xmlDocPtr doc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXPtrEval(expr: *const c_char, doc: *mut _xmlDoc) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::xpointer::xmlXPtrEval(expr, doc))
}

// ═══════════════════════════════════════════════════════════════════════════════
// 15. XInclude
// ═══════════════════════════════════════════════════════════════════════════════

/// Process XInclude nodes in a document.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlXIncludeProcess(xmlDocPtr doc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXIncludeProcess(doc: *mut _xmlDoc) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::xinclude::xinclude_process(doc))
}

/// Process XInclude nodes with flags.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlXIncludeProcessFlags(xmlDocPtr doc, int flags);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlXIncludeProcessFlags(doc: *mut _xmlDoc, flags: c_int) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::xinclude::xinclude_process_flags(doc, flags, ptr::null_mut())
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 16. Catalog
// ═══════════════════════════════════════════════════════════════════════════════

/// Load a catalog.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlCatalogPtr xmlCatalogLoad(const char *catalogs);
/// ```
#[no_mangle]
pub extern "C" fn xmlCatalogLoad(catalogs: *const c_char) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        if catalogs.is_null() {
            return ptr::null_mut();
        }
        crate::libxml2::xml::catalog::load_catalog(catalogs)
    })
}

/// Resolve a public ID.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlCharPtr xmlCatalogResolvePublic(const xmlChar *pubID);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCatalogResolvePublic(pubID: *const xmlChar) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if pubID.is_null() {
            return ptr::null_mut();
        }
        crate::libxml2::xml::catalog::resolve_public(pubID)
    })
}

/// Resolve a system ID.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlCharPtr xmlCatalogResolveSystem(const xmlChar *sysID);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCatalogResolveSystem(sysID: *const xmlChar) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if sysID.is_null() {
            return ptr::null_mut();
        }
        crate::libxml2::xml::catalog::resolve_system(sysID)
    })
}

/// Resolve a URI.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlCharPtr xmlCatalogResolveURI(const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCatalogResolveURI(URI: *const xmlChar) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if URI.is_null() {
            return ptr::null_mut();
        }
        crate::libxml2::xml::catalog::resolve_uri(URI)
    })
}

/// Set catalog defaults.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlCatalogSetDefaults(xmlCatalogAllowValue allow);
/// ```
#[no_mangle]
pub extern "C" fn xmlCatalogSetDefaults(allow: c_int) {
    crate::libxml2::c_heap(|| crate::libxml2::xml::catalog::set_defaults(allow))
}

/// Get catalog defaults.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlCatalogAllowValue xmlCatalogGetDefaults(void);
/// ```
#[no_mangle]
pub extern "C" fn xmlCatalogGetDefaults() -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::catalog::get_defaults())
}

/// Add a catalog.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCatalogAdd(const xmlChar *type, const xmlChar *orig, const xmlChar *replace);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCatalogAdd(
    type_: *const xmlChar,
    orig: *const xmlChar,
    replace: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if type_.is_null() || orig.is_null() || replace.is_null() {
            return -1;
        }
        crate::libxml2::xml::catalog::add(type_, orig, replace)
    })
}

/// Remove a catalog entry.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCatalogRemove(const xmlChar *value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCatalogRemove(value: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| {
        if value.is_null() {
            return 0;
        }
        crate::libxml2::xml::catalog::remove(value)
    })
}

/// Dump the catalog in XML format to a FILE* (upstream catalog.h:
/// 1-argument form — R-000176, the candidate previously took a spurious
/// second `xmlCatalogPtr` argument).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlCatalogDump(FILE *out);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCatalogDump(output: *mut c_void) {
    crate::libxml2::c_heap(|| {
        if output.is_null() {
            return;
        }
        let doc = crate::libxml2::xml::catalog::dump_doc();
        if doc.is_null() {
            return;
        }
        let mut mem: *mut xmlChar = ptr::null_mut();
        let mut size: c_int = 0;
        crate::libxml2::xml::tree::xmlDocDumpFormatMemory(doc, &mut mem, &mut size, 1);
        if !mem.is_null() {
            libc::fwrite(
                mem as *const c_void,
                1,
                size as usize,
                output as *mut libc::FILE,
            );
            xmlFreeImpl(mem as *mut c_void);
        }
        crate::libxml2::xml::tree::free_doc(doc);
    })
}

/// Save the catalog to a file (upstream `xmlCatalogSave`).
///
/// Returns 0 on success, -1 on failure.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCatalogSave(const char *filename);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlCatalogSave(filename: *const c_char) -> c_int {
    crate::libxml2::c_heap(|| {
        if filename.is_null() {
            return -1;
        }
        let doc = crate::libxml2::xml::catalog::dump_doc();
        if doc.is_null() {
            return -1;
        }
        let mut mem: *mut xmlChar = ptr::null_mut();
        let mut size: c_int = 0;
        crate::libxml2::xml::tree::xmlDocDumpFormatMemory(doc, &mut mem, &mut size, 1);
        let mut ret: c_int = -1;
        if !mem.is_null() {
            let fp = libc::fopen(filename, c"w".as_ptr() as *const c_char);
            if !fp.is_null() {
                let written = libc::fwrite(mem as *const c_void, 1, size as usize, fp);
                ret = if written == size as usize { 0 } else { -1 };
                libc::fclose(fp);
            }
            xmlFreeImpl(mem as *mut c_void);
        }
        crate::libxml2::xml::tree::free_doc(doc);
        ret
    })
}

/// Clean up the catalog subsystem.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlCatalogCleanup(void);
/// ```
#[no_mangle]
pub extern "C" fn xmlCatalogCleanup() {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::catalog::cleanup();
    })
}

/// Convert all the SGML catalog entries as XML ones (upstream catalog.c:
/// returns 0 on success, -1 otherwise — R-000176, the candidate previously
/// returned a dump document).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCatalogConvert(void);
/// ```
///
/// The candidate's catalog stores XML-flavored entries natively (there is no
/// separate SGML table to convert), so once the catalog is initialized the
/// conversion succeeds as a no-op, matching upstream's successful-return
/// contract.
#[no_mangle]
pub extern "C" fn xmlCatalogConvert() -> c_int {
    crate::libxml2::c_heap(|| {
        if !crate::libxml2::xml::catalog::is_initialized() {
            return -1;
        }
        0
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 17. HTML
// ═══════════════════════════════════════════════════════════════════════════════

/// Parse an HTML document from a file.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// htmlDocPtr htmlParseFile(const char *filename, const char *encoding);
/// ```
#[no_mangle]
pub const unsafe extern "C" fn htmlParseFile(
    _filename: *const c_char,
    _encoding: *const c_char,
) -> *mut _xmlDoc {
    // Phase 1: STUB
    ptr::null_mut()
}

/// Parse an HTML document from memory.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// htmlDocPtr htmlParseMemory(const char *buffer, int size);
/// ```
#[no_mangle]
pub const unsafe extern "C" fn htmlParseMemory(
    _buffer: *const c_char,
    _size: c_int,
) -> *mut _xmlDoc {
    // Phase 1: STUB
    ptr::null_mut()
}

/// Parse an HTML document from a document string.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// htmlDocPtr htmlParseDoc(const xmlChar *cur, const char *encoding);
/// ```
#[no_mangle]
pub const unsafe extern "C" fn htmlParseDoc(
    _cur: *const xmlChar,
    _encoding: *const c_char,
) -> *mut _xmlDoc {
    // Phase 1: STUB
    ptr::null_mut()
}

/// Create an HTML parser context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// Free an HTML parser context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void htmlFreeParserCtxt(htmlParserCtxtPtr ctxt);
/// ```
#[no_mangle]
pub extern "C" fn htmlFreeParserCtxt(ctxt: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe { crate::libxml2::xml::html::free_parser_ctxt(ctxt) })
}

/// Initialize the HTML parser.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void htmlInitParser(void);
/// ```
#[no_mangle]
pub const extern "C" fn htmlInitParser() {
    // Phase 1: STUB
}

/// Clean up the HTML parser.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void htmlCleanupParser(void);
/// ```
#[no_mangle]
pub const extern "C" fn htmlCleanupParser() {
    // Phase 1: STUB
}

// ═══════════════════════════════════════════════════════════════════════════════
// 17.5. Validation (DTD)
// ═══════════════════════════════════════════════════════════════════════════════

/// Create a new validation context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlValidCtxtPtr xmlNewValidCtxt(void);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlNewValidCtxt() -> *mut _xmlValidCtxt {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::new_valid_ctxt())
}

/// Free a validation context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeValidCtxt(xmlValidCtxtPtr ctxt);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeValidCtxt(ctxt: *mut _xmlValidCtxt) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::free_valid_ctxt(ctxt);
    })
}

/// Set error and warning callbacks on a validation context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlSetValidErrors(xmlValidCtxtPtr ctxt,
///                        xmlGenericErrorFunc err,
///                        xmlGenericErrorFunc warn,
///                        void *data);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlSetValidErrors(
    ctxt: *mut _xmlValidCtxt,
    err: Option<xmlGenericErrorFunc>,
    warn: Option<xmlGenericErrorFunc>,
    data: *mut c_void,
) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::set_valid_errors(ctxt, err, warn, data);
    })
}

/// Validate a document against its DTD.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateDocument(xmlValidCtxtPtr ctxt, xmlDocPtr doc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateDocument(ctxt: *mut _xmlValidCtxt, doc: *mut _xmlDoc) -> c_int {
    crate::libxml2::c_heap(|| {
        if doc.is_null() {
            return 0;
        }
        if !crate::libxml2::xml::validation::load_external_subset(ctxt, doc) {
            return 0;
        }
        crate::libxml2::xml::validation::validate_document(ctxt, doc)
    })
}

/// Final validation pass (check ID/IDREF consistency).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateDocumentFinal(xmlValidCtxtPtr ctxt, xmlDocPtr doc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateDocumentFinal(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_document_final(ctxt, doc))
}

/// Validate an element node against its DTD declarations.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateElement(xmlValidCtxtPtr ctxt,
///                        xmlDocPtr doc,
///                        xmlNodePtr elem);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateElement(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_element(ctxt, doc, elem))
}

/// Validate an attribute declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateAttributeDecl(xmlValidCtxt *ctxt,
///                              xmlDoc *doc,
///                              xmlAttribute *attr);
/// ```
///
/// 11.1-Z.3 signature court: the pre-Z.3 candidate declared a fourth
/// `xmlNodePtr elem` argument that does not exist upstream (valid.h 2.15.3).
#[no_mangle]
pub unsafe extern "C" fn xmlValidateAttributeDecl(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    attr: *mut _xmlAttribute,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_attribute_decl(ctxt, doc, attr)
    })
}

/// Validate an attribute value against its declared type.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateAttributeValue(int type, const xmlChar *value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateAttributeValue(atype: c_int, value: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_attribute_value(atype, value)
    })
}

/// Validate a NOTATION reference.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateNotationUse(xmlValidCtxtPtr ctxt,
///                            xmlDocPtr doc,
///                            const xmlChar *notationName);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateNotationUse(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    notation_name: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_notation_use(ctxt, doc, notation_name)
    })
}

/// Validate an ID value (check uniqueness).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateID(xmlValidCtxtPtr ctxt,
///                   xmlDocPtr doc,
///                   xmlNodePtr node,
///                   const xmlChar *value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateID(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    node: *mut _xmlNode,
    value: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_id(ctxt, doc, node, value))
}

/// Validate an IDREF value (check it references a known ID; upstream
/// valid.h 2.15 has no `node` argument — R-000176).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateIDRef(xmlValidCtxt *ctxt, xmlDoc *doc,
///                      const xmlChar *value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateIDRef(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    value: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_id_ref(ctxt, doc, ptr::null_mut(), value)
    })
}

/// Validate IDREFS (whitespace-separated list of IDREFs; upstream valid.h
/// 2.15 has no `node` argument — R-000176).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateIDRefs(xmlValidCtxt *ctxt, xmlDoc *doc,
///                       const xmlChar *value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateIDRefs(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    value: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_id_refs(ctxt, doc, ptr::null_mut(), value)
    })
}

/// Validate an NCName value (modern 2-arg form, upstream tree.c).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateNCName(const xmlChar *value, int space);
/// ```
///
/// Returns -1 on NULL, 0 if valid, 1 if invalid.
#[no_mangle]
pub unsafe extern "C" fn xmlValidateNCName(value: *const xmlChar, space: c_int) -> c_int {
    // libxml2 2.9.14's xmlValidateNCName, through the crate's port.
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::abi::port_bridge::validate(value, space, crate::port::tree::validate_ncname)
    })
}

/// Validate a QName value (modern 2-arg form, upstream tree.c).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateQName(const xmlChar *value, int space);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateQName(value: *const xmlChar, space: c_int) -> c_int {
    // libxml2 2.9.14's xmlValidateQName, through the crate's port.
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::abi::port_bridge::validate(value, space, crate::port::tree::validate_qname)
    })
}

/// Validate an XML Name value (modern 2-arg form, upstream tree.c).
///
/// # UPSTREAM-PARITY / HISTORICAL
///
/// Since libxml2 2.12 the DSO symbol carries a second `int space` parameter
/// with inverted return semantics (0 valid / 1 invalid / -1 NULL); the
/// pre-2.12 1-arg form no longer exists in the DSO. The candidate matches
/// the current oracle. (The 1-arg semantics live on as xmlValidateNameValue.)
///
/// ```c
/// int xmlValidateName(const xmlChar *value, int space);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateName(value: *const xmlChar, space: c_int) -> c_int {
    // libxml2 2.9.14's xmlValidateName, through the crate's port.
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::abi::port_bridge::validate(value, space, crate::port::tree::validate_name)
    })
}

/// Validate an NMToken value (modern 2-arg form, upstream tree.c).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateNMToken(const xmlChar *value, int space);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateNMToken(value: *const xmlChar, space: c_int) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_nmtoken_space(value, space))
}

/// Validate a Name value (1-arg form, upstream valid.c).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateNameValue(const xmlChar *value);
/// ```
///
/// Returns 1 if valid, 0 if not (NULL included).
#[no_mangle]
pub unsafe extern "C" fn xmlValidateNameValue(value: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_name_value(value))
}

/// Validate a whitespace-separated list of Names (separator is exactly
/// 0x20, upstream erratum E20).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateNamesValue(const xmlChar *value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateNamesValue(value: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_names_value(value))
}

/// Validate an Nmtoken value (1-arg form, upstream valid.c).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateNmtokenValue(const xmlChar *value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateNmtokenValue(value: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_nmtoken_value(value))
}

/// Validate a whitespace-separated list of Nmtokens.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateNmtokensValue(const xmlChar *value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateNmtokensValue(value: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_nmtokens_value(value))
}

/// Validate a single element declaration (VC: Unique Element Type
/// Declaration, VC: No Duplicate Types).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateElementDecl(xmlValidCtxtPtr ctxt,
///                            xmlDocPtr doc,
///                            xmlElementPtr elem);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateElementDecl(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlElement,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_element_decl(ctxt, doc, elem)
    })
}

/// Validate a notation declaration.
///
/// # UPSTREAM-PARITY
///
/// Modern libxml2 has no validity constraint on notation declarations; the
/// oracle returns 1 unconditionally (verified by DSO disassembly).
///
/// ```c
/// int xmlValidateNotationDecl(xmlValidCtxtPtr ctxt,
///                             xmlDocPtr doc,
///                             xmlNotationPtr nota);
/// ```
#[no_mangle]
pub const unsafe extern "C" fn xmlValidateNotationDecl(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    nota: *mut _xmlNotation,
) -> c_int {
    crate::libxml2::xml::validation::validate_notation_decl(ctxt, doc, nota)
}

/// Validate a single attribute against its declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateOneAttribute(xmlValidCtxtPtr ctxt,
///                             xmlDocPtr doc,
///                             xmlNodePtr elem,
///                             xmlAttrPtr attr,
///                             const xmlChar *value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateOneAttribute(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
    attr: *mut _xmlAttr,
    value: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_one_attribute(ctxt, doc, elem, attr, value)
    })
}

/// Validate a single element against its declaration (without recursing).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateOneElement(xmlValidCtxtPtr ctxt,
///                           xmlDocPtr doc,
///                           xmlNodePtr elem);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateOneElement(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_one_element(ctxt, doc, elem)
    })
}

/// Validate a namespace declaration attribute.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateOneNamespace(xmlValidCtxtPtr ctxt,
///                             xmlDocPtr doc,
///                             xmlNodePtr elem,
///                             const xmlChar *prefix,
///                             xmlNsPtr ns,
///                             const xmlChar *value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateOneNamespace(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
    prefix: *const xmlChar,
    ns: *mut _xmlNs,
    value: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_one_namespace(ctxt, doc, elem, prefix, ns, value)
    })
}

/// Push a new element start onto the validation stack (streaming DTD
/// validation).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidatePushElement(xmlValidCtxtPtr ctxt,
///                            xmlDocPtr doc,
///                            xmlNodePtr elem,
///                            const xmlChar *qname);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidatePushElement(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
    qname: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_push_element(ctxt, doc, elem, qname)
    })
}

/// Push character data onto the validation stack.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidatePushCData(xmlValidCtxtPtr ctxt,
///                          const xmlChar *data,
///                          int len);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidatePushCData(
    ctxt: *mut _xmlValidCtxt,
    data: *const xmlChar,
    len: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_push_cdata(ctxt, data, len))
}

/// Pop an element end from the validation stack.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidatePopElement(xmlValidCtxtPtr ctxt,
///                           xmlDocPtr doc,
///                           xmlNodePtr elem,
///                           const xmlChar *qname);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidatePopElement(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
    qname: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_pop_element(ctxt, doc, elem, qname)
    })
}

/// Build the content-model automaton for an element declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidBuildContentModel(xmlValidCtxtPtr ctxt,
///                               xmlElementPtr elem);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidBuildContentModel(
    ctxt: *mut _xmlValidCtxt,
    elem: *mut _xmlElement,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_build_content_model(ctxt, elem)
    })
}

/// Add an attribute to the document's ID table.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlIDPtr xmlAddID(xmlValidCtxtPtr ctxt,
///                   xmlDocPtr doc,
///                   const xmlChar *value,
///                   xmlAttrPtr attr);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlAddID(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    value: *const xmlChar,
    attr: *mut _xmlAttr,
) -> *mut _xmlID {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::add_id(ctxt, doc, value, attr))
}

/// Remove an attribute from the document's ID table.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlRemoveID(xmlDocPtr doc, xmlAttrPtr attr);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlRemoveID(doc: *mut _xmlDoc, attr: *mut _xmlAttr) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::remove_id(doc, attr))
}

/// Register an IDREF in the document's ref table.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlRefPtr xmlAddRef(xmlValidCtxtPtr ctxt,
///                     xmlDocPtr doc,
///                     const xmlChar *value,
///                     xmlAttrPtr attr);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlAddRef(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    value: *const xmlChar,
    attr: *mut _xmlAttr,
) -> *mut _xmlRef {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::add_ref(ctxt, doc, value, attr))
}

/// Remove an attribute's IDREF entries.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlRemoveRef(xmlDocPtr doc, xmlAttrPtr attr);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlRemoveRef(doc: *mut _xmlDoc, attr: *mut _xmlAttr) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::remove_ref(doc, attr))
}

/// Add an ID without a validation context (2.13+).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlAddIDSafe(xmlAttrPtr attr, const xmlChar *value);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlAddIDSafe(attr: *mut _xmlAttr, value: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::add_id_safe(attr, value))
}

/// Free an ID hash table.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeIDTable(xmlIDTablePtr table);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeIDTable(table: *mut c_void) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::free_id_table(
            table as *mut crate::libxml2::xml::hash::HashTable,
        );
    })
}

/// Free an IDREF hash table.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeRefTable(xmlRefTablePtr table);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlFreeRefTable(table: *mut c_void) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::free_ref_table(
            table as *mut crate::libxml2::xml::hash::HashTable,
        );
    })
}

/// Look up the attribute holding an ID.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlAttrPtr xmlGetID(xmlDocPtr doc, const xmlChar *ID);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetID(doc: *mut _xmlDoc, id: *const xmlChar) -> *mut _xmlAttr {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::get_id(doc, id))
}

/// Look up the list of references for an ID.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlListPtr xmlGetRefs(xmlDocPtr doc, const xmlChar *ID);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetRefs(doc: *mut _xmlDoc, id: *const xmlChar) -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::get_refs(doc, id) as *mut c_void)
}

/// Is this attribute an ID?
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlIsID(xmlDocPtr doc, xmlNodePtr elem, xmlAttrPtr attr);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlIsID(
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
    attr: *mut _xmlAttr,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::is_id(doc, elem, attr))
}

/// Is this attribute an IDREF?
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlIsRef(xmlDocPtr doc, xmlNodePtr elem, xmlAttrPtr attr);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlIsRef(
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
    attr: *mut _xmlAttr,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::is_ref(doc, elem, attr))
}

/// Search a DTD for an element declaration (with QName splitting).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlElementPtr xmlGetDtdElementDesc(xmlDtdPtr dtd, const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetDtdElementDesc(
    dtd: *mut _xmlDtd,
    name: *const xmlChar,
) -> *mut _xmlElement {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::get_dtd_element_desc(dtd, name))
}

/// Search a DTD for an attribute declaration (with QName splitting).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlAttributePtr xmlGetDtdAttrDesc(xmlDtdPtr dtd,
///                                   const xmlChar *elem,
///                                   const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetDtdAttrDesc(
    dtd: *mut _xmlDtd,
    elem: *const xmlChar,
    name: *const xmlChar,
) -> *mut _xmlAttribute {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::get_dtd_attr_desc(dtd, elem, name))
}

/// Search a DTD for a qualified element declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlElementPtr xmlGetDtdQElementDesc(xmlDtdPtr dtd,
///                                     const xmlChar *name,
///                                     const xmlChar *prefix);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetDtdQElementDesc(
    dtd: *mut _xmlDtd,
    name: *const xmlChar,
    prefix: *const xmlChar,
) -> *mut _xmlElement {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::get_dtd_qelement_desc(dtd, name, prefix)
    })
}

/// Search a DTD for a qualified attribute declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlAttributePtr xmlGetDtdQAttrDesc(xmlDtdPtr dtd,
///                                    const xmlChar *elem,
///                                    const xmlChar *name,
///                                    const xmlChar *prefix);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetDtdQAttrDesc(
    dtd: *mut _xmlDtd,
    elem: *const xmlChar,
    name: *const xmlChar,
    prefix: *const xmlChar,
) -> *mut _xmlAttribute {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::get_dtd_qattr_desc(dtd, elem, name, prefix)
    })
}

/// Search a DTD for a notation declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNotationPtr xmlGetDtdNotationDesc(xmlDtdPtr dtd, const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlGetDtdNotationDesc(
    dtd: *mut _xmlDtd,
    name: *const xmlChar,
) -> *mut _xmlNotation {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::get_dtd_notation_desc(dtd, name))
}

/// Validate the root element of a document.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateRoot(xmlValidCtxtPtr ctxt, xmlDocPtr doc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateRoot(ctxt: *mut _xmlValidCtxt, doc: *mut _xmlDoc) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_root(ctxt, doc))
}

/// Validate element content against its content model.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateContent(xmlValidCtxtPtr ctxt,
///                        xmlNodePtr node,
///                        xmlDocPtr doc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateContent(
    ctxt: *mut _xmlValidCtxt,
    node: *mut _xmlNode,
    doc: *mut _xmlDoc,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_content(ctxt, node, doc))
}

/// Check if an element is declared as mixed content.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlIsMixedElement(xmlDocPtr doc, const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlIsMixedElement(doc: *mut _xmlDoc, name: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::is_mixed_element(doc, name))
}

/// Check if an element is declared as EMPTY.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlIsEmptyElement(xmlDocPtr doc, const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlIsEmptyElement(doc: *mut _xmlDoc, name: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::is_empty_element(doc, name))
}

/// Validate a DTD's declarations.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateDtd(xmlValidCtxtPtr ctxt,
///                    xmlDocPtr doc,
///                    xmlDtdPtr dtd);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateDtd(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    dtd: *mut _xmlDtd,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_dtd(ctxt, doc, dtd))
}

/// Final DTD validation (ID/IDREF consistency).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateDtdFinal(xmlValidCtxtPtr ctxt, xmlDocPtr doc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateDtdFinal(ctxt: *mut _xmlValidCtxt, doc: *mut _xmlDoc) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::validate_dtd_final(ctxt, doc))
}

/// Validate that a value is in an enumeration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateEnumeration(xmlValidCtxtPtr ctxt,
///                            const xmlChar *value,
///                            xmlEnumerationPtr tree);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xmlValidateEnumeration(
    ctxt: *mut _xmlValidCtxt,
    value: *const xmlChar,
    tree: *mut _xmlEnumeration,
) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::validate_enumeration(ctxt, value, tree)
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 18. Debug / Miscellaneous
// ═══════════════════════════════════════════════════════════════════════════════

/// Dump a document to a file for debugging.
/// Get the path to the current executable.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// char *xmlGetBinaryPath(void);
/// ```
#[no_mangle]
pub const extern "C" fn xmlGetBinaryPath() -> *mut c_char {
    // Phase 1: STUB
    ptr::null_mut()
}

/// Get the path to the current executable's home directory.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// char *xmlGetHomeOfBinary(void);
/// ```
#[no_mangle]
pub const extern "C" fn xmlGetHomeOfBinary() -> *mut c_char {
    // Phase 1: STUB
    ptr::null_mut()
}

// ═══════════════════════════════════════════════════════════════════════════════
// SAX2 default callback entry points (upstream SAX2.c)
// ═══════════════════════════════════════════════════════════════════════════════
//
// These are the public `xmlSAX2*` callback functions that downstream code
// installs into `xmlSAXHandler` structures. They are the same implementations
// the candidate's default SAX handler uses; exporting them under the
// upstream names is required for ABI parity (R-000136 closure).

/// Upstream SAX2.c `xmlSAX2StartDocument` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2StartDocument(ctx: *mut c_void) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::startDocument(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2EndDocument` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2EndDocument(ctx: *mut c_void) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::endDocument(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2StartElementNs` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2StartElementNs(
    ctx: *mut c_void,
    localname: *const xmlChar,
    prefix: *const xmlChar,
    URI: *const xmlChar,
    nb_namespaces: c_int,
    namespaces: *mut *const xmlChar,
    nb_attributes: c_int,
    nb_defaulted: c_int,
    attributes: *mut *const xmlChar,
) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::startElementNs(
            ctx,
            localname,
            prefix,
            URI,
            nb_namespaces,
            namespaces,
            nb_attributes,
            nb_defaulted,
            attributes,
        )
    })
}

/// Upstream SAX2.c `xmlSAX2EndElementNs` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2EndElementNs(
    ctx: *mut c_void,
    localname: *const xmlChar,
    prefix: *const xmlChar,
    URI: *const xmlChar,
) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::endElementNs(
            ctx, localname, prefix, URI,
        )
    })
}

/// Upstream SAX2.c `xmlSAX2Characters` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2Characters(ctx: *mut c_void, ch: *const xmlChar, len: c_int) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::characters(ctx, ch, len)
    })
}

/// Upstream SAX2.c `xmlSAX2IgnorableWhitespace` — public entry point of the
/// default handler.
///
/// # UPSTREAM-PARITY (SAX2.c 2.15.3)
///
/// ```c
/// void
/// xmlSAX2IgnorableWhitespace(void *ctx ATTRIBUTE_UNUSED,
///                            const xmlChar *ch ATTRIBUTE_UNUSED,
///                            int len ATTRIBUTE_UNUSED)
/// {
/// }
/// ```
///
/// The function is a DELIBERATE no-op: it is the sentinel the parser installs
/// into `sax->ignorableWhitespace` to suppress whitespace-only character data
/// (`xmlInitParserCtxt` when `xmlKeepBlanksDefaultValue == 0`, and
/// nokogiri's `xmlCtxtSetOptions` polyfill for pre-2.13 libxml2). `xmlCharacters`
/// only invokes the `ignorableWhitespace` slot when it differs from
/// `characters`, so delegating to `characters` here (as an earlier revision
/// did) would resurrect exactly the text the sentinel exists to drop.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2IgnorableWhitespace(
    _ctx: *mut c_void,
    _ch: *const xmlChar,
    _len: c_int,
) {
    crate::libxml2::c_heap(|| {})
}

/// Upstream SAX2.c `xmlSAX2Comment` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2Comment(ctx: *mut c_void, value: *const xmlChar) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::comment(ctx, value)
    })
}

/// Upstream SAX2.c `xmlSAX2ProcessingInstruction` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2ProcessingInstruction(
    ctx: *mut c_void,
    target: *const xmlChar,
    data: *const xmlChar,
) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::processingInstruction(
            ctx, target, data,
        )
    })
}

/// Upstream SAX2.c `xmlSAX2CDataBlock` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2CDataBlock(ctx: *mut c_void, value: *const xmlChar, len: c_int) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::cdataBlock(ctx, value, len)
    })
}

/// Upstream SAX2.c `xmlSAX2InternalSubset` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2InternalSubset(
    ctx: *mut c_void,
    name: *const xmlChar,
    ExternalID: *const xmlChar,
    SystemID: *const xmlChar,
) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::internalSubset(
            ctx, name, ExternalID, SystemID,
        )
    })
}

/// Upstream SAX2.c `xmlSAX2ExternalSubset` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2ExternalSubset(
    ctx: *mut c_void,
    name: *const xmlChar,
    ExternalID: *const xmlChar,
    SystemID: *const xmlChar,
) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::externalSubset(
            ctx, name, ExternalID, SystemID,
        )
    })
}

/// Upstream SAX2.c `xmlSAX2EntityDecl` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2EntityDecl(
    ctx: *mut c_void,
    name: *const xmlChar,
    type_: c_int,
    publicId: *const xmlChar,
    systemId: *const xmlChar,
    content: *mut xmlChar,
) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::entityDecl(
            ctx, name, type_, publicId, systemId, content,
        )
    })
}

/// Upstream SAX2.c `xmlSAX2AttributeDecl` — public entry point of the default handler.
#[no_mangle]
pub const unsafe extern "C" fn xmlSAX2AttributeDecl(
    ctx: *mut c_void,
    elem: *const xmlChar,
    fullname: *const xmlChar,
    type_: c_int,
    def: c_int,
    defaultValue: *const xmlChar,
    tree: *mut crate::libxml2::abi::structs::_xmlEnumeration,
) {
    crate::libxml2::xml::sax::default::default_sax_handler::attributeDecl(
        ctx,
        elem,
        fullname,
        type_,
        def,
        defaultValue,
        tree,
    )
}

/// Upstream SAX2.c `xmlSAX2ElementDecl` — public entry point of the default handler.
#[no_mangle]
pub const unsafe extern "C" fn xmlSAX2ElementDecl(
    ctx: *mut c_void,
    name: *const xmlChar,
    type_: c_int,
    content: *mut crate::libxml2::abi::structs::_xmlElementContent,
) {
    crate::libxml2::xml::sax::default::default_sax_handler::elementDecl(ctx, name, type_, content)
}

/// Upstream SAX2.c `xmlSAX2NotationDecl` — public entry point of the default handler.
#[no_mangle]
pub const unsafe extern "C" fn xmlSAX2NotationDecl(
    ctx: *mut c_void,
    name: *const xmlChar,
    publicId: *const xmlChar,
    systemId: *const xmlChar,
) {
    crate::libxml2::xml::sax::default::default_sax_handler::notationDecl(
        ctx, name, publicId, systemId,
    )
}

/// Upstream SAX2.c `xmlSAX2UnparsedEntityDecl` — public entry point of the default handler.
#[no_mangle]
pub const unsafe extern "C" fn xmlSAX2UnparsedEntityDecl(
    ctx: *mut c_void,
    name: *const xmlChar,
    publicId: *const xmlChar,
    systemId: *const xmlChar,
    notationName: *const xmlChar,
) {
    crate::libxml2::xml::sax::default::default_sax_handler::unparsedEntityDecl(
        ctx,
        name,
        publicId,
        systemId,
        notationName,
    )
}

/// Upstream SAX2.c `xmlSAX2ResolveEntity` — public entry point of the default handler.
#[no_mangle]
pub const unsafe extern "C" fn xmlSAX2ResolveEntity(
    ctx: *mut c_void,
    publicId: *const xmlChar,
    systemId: *const xmlChar,
) -> *mut crate::libxml2::abi::structs::_xmlParserInput {
    crate::libxml2::xml::sax::default::default_sax_handler::resolveEntity(ctx, publicId, systemId)
}

/// Upstream SAX2.c `xmlSAX2IsStandalone` — public entry point of the default handler.
#[no_mangle]
pub const unsafe extern "C" fn xmlSAX2IsStandalone(ctx: *mut c_void) -> c_int {
    crate::libxml2::xml::sax::default::default_sax_handler::isStandalone(ctx)
}

/// Upstream SAX2.c `xmlSAX2HasInternalSubset` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2HasInternalSubset(ctx: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::hasInternalSubset(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2HasExternalSubset` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2HasExternalSubset(ctx: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::hasExternalSubset(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2GetEntity` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2GetEntity(
    ctx: *mut c_void,
    name: *const xmlChar,
) -> *mut crate::libxml2::abi::structs::_xmlEntity {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::getEntity(ctx, name)
    })
}

/// Upstream SAX2.c `xmlSAX2GetParameterEntity` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2GetParameterEntity(
    ctx: *mut c_void,
    name: *const xmlChar,
) -> *mut crate::libxml2::abi::structs::_xmlEntity {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::getParameterEntity(ctx, name)
    })
}

/// Upstream SAX2.c `xmlSAX2GetLineNumber` — public entry point of the
/// default handler (SAX locator callback).
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2GetLineNumber(ctx: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::getLineNumber(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2GetColumnNumber`.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2GetColumnNumber(ctx: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::getColumnNumber(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2GetPublicId`.
#[no_mangle]
pub const unsafe extern "C" fn xmlSAX2GetPublicId(ctx: *mut c_void) -> *const xmlChar {
    crate::libxml2::xml::sax::default::default_sax_handler::getPublicId(ctx)
}

/// Upstream SAX2.c `xmlSAX2GetSystemId`.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2GetSystemId(ctx: *mut c_void) -> *const xmlChar {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::getSystemId(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2StartElement` — SAX1 start-element entry point.
/// The candidate parser dispatches through the SAX2 (namespaced) callbacks;
/// this wrapper maps to the SAX1 handler when installed.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2StartElement(
    ctx: *mut c_void,
    name: *const xmlChar,
    atts: *mut *const xmlChar,
) {
    crate::libxml2::c_heap(|| {
        // UPSTREAM-PARITY (SAX2.c xmlSAX2StartElement): an HTML parser context
        // routes the SAX1 start element to xmlSAX2StartHtmlElement, which is the
        // single tree-building authority for the HTML push parser. Without this
        // branch the SAX1 entry would re-invoke `sax.startElement` (recursion).
        let ctxt = ctx as *mut crate::libxml2::abi::structs::_xmlParserCtxt;
        if !ctxt.is_null() && unsafe { (*ctxt).html } != 0 {
            unsafe { crate::libxml2::xml::html::sax1_start_element_html(ctxt, name, atts) };
            return;
        }
        // The candidate parser core invokes startElementNs; the SAX1 shim is
        // provided by the dispatch layer. When this entry point is installed
        // directly on a handler, route through the internal SAX1 path.
        crate::libxml2::xml::sax::dispatch::SaxDispatcher::sax1_start_element(ctx, name, atts);
    })
}

/// Upstream SAX2.c `xmlSAX2EndElement` — SAX1 end-element entry point.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2EndElement(ctx: *mut c_void, name: *const xmlChar) {
    crate::libxml2::c_heap(|| {
        let ctxt = ctx as *mut crate::libxml2::abi::structs::_xmlParserCtxt;
        if !ctxt.is_null() && unsafe { (*ctxt).html } != 0 {
            unsafe { crate::libxml2::xml::html::sax1_end_element_html(ctxt) };
            let _ = name;
            return;
        }
        crate::libxml2::xml::sax::dispatch::SaxDispatcher::sax1_end_element(ctx, name);
    })
}

/// Upstream SAX2.c `xmlSAX2SetDocumentLocator` — public entry point of the default handler.
#[no_mangle]
pub const unsafe extern "C" fn xmlSAX2SetDocumentLocator(
    ctx: *mut c_void,
    loc: *mut crate::libxml2::abi::callbacks::_xmlSAXLocator,
) {
    crate::libxml2::xml::sax::default::default_sax_handler::setDocumentLocator(ctx, loc)
}

/// Upstream SAX2.c `xmlSAX2Reference` — public entry point of the default handler.
#[no_mangle]
pub unsafe extern "C" fn xmlSAX2Reference(ctx: *mut c_void, name: *const xmlChar) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::reference(ctx, name)
    })
}

#[cfg(test)]
mod tests {
    use super::xml_number_to_string;

    /// R-000166: number-to-string follows upstream xmlXPathFormatNumber —
    /// verified byte-identical against the oracle (xsltproc) on the t4/n3
    /// differential corpora. Cases here are exact doubles or
    /// rounding-robust formats (parser-dependent literals are covered by the
    /// differential corpora, not unit tests).
    #[allow(clippy::approx_constant)]
    #[test]
    fn test_xml_number_to_string_parity_cases() {
        let cases: &[(f64, &str)] = &[
            (1234567.891, "1234567.891"),
            (0.1 + 0.2, "0.3"),
            (1.0 / 3.0, "0.333333333333333"),
            (1e20, "1e+20"),
            (1e-5, "0.00001"),
            (123456789012345678901234567890.0, "1.23456789012346e+29"),
            (1e100, "1e+100"),
            (-1e100, "-1e+100"),
            (1.5e-100, "1.5e-100"),
            (1e9, "1000000000"),
            (0.00001, "0.00001"),
            (9.99e-6, "9.99e-06"),
            (2147483646.0, "2147483646"),
            (2147483648.0, "2.147483648e+09"),
            (-2147483647.0, "-2147483647"),
            (-2147483649.0, "-2.147483649e+09"),
            (0.5, "0.5"),
            (1.0 / 7.0, "0.142857142857143"),
            (2.675, "2.675"),
            (3.141592653589793, "3.141592653589793"),
            (-0.0, "0"),
            (0.0, "0"),
            (f64::INFINITY, "Infinity"),
            (f64::NEG_INFINITY, "-Infinity"),
            (f64::NAN, "NaN"),
            (0.30000000000000004, "0.3"),
            (2.2250738585072014e-308, "2.2250738585072e-308"),
            (5e-324, "4.94065645841247e-324"),
        ];
        for (n, expected) in cases {
            assert_eq!(&xml_number_to_string(*n), expected, "value: {}", n);
        }
    }

    /// xmlNewChild with a non-NULL content creates the element and appends a
    /// text child (upstream tree.c xmlNewChild -> xmlNewDocNode ->
    /// xmlNewDocText + xmlAddChild; tree2.c relies on it — Phase-12
    /// EXTERNAL-CONSUMERS court).
    ///
    /// # Safety
    ///
    /// - The doc and nodes are created and freed exactly once within the
    ///   test; pointers are asserted non-NULL before dereference.
    #[test]
    fn test_xml_new_child_with_content() {
        unsafe {
            let doc = crate::libxml2::xml::tree::new_doc(
                c"1.0".as_ptr() as *const crate::libxml2::abi::types::xmlChar
            );
            assert!(!doc.is_null());
            let root = crate::libxml2::xml::tree::new_node(
                core::ptr::null_mut(),
                c"root".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );
            assert!(!root.is_null());
            crate::libxml2::xml::tree::doc_set_root_element(doc, root);

            let child = super::xmlNewChild(
                root,
                core::ptr::null_mut(),
                c"node1".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                c"content of node 1".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );
            assert!(!child.is_null());
            assert!(
                !(*child).children.is_null(),
                "content must become a text child"
            );
            assert_eq!(
                crate::libxml2::abi::types::xmlElementType::XML_TEXT_NODE as i32,
                (*(*child).children).type_
            );
            let text = crate::libxml2::xml::string::xmlstr_to_bytes((*(*child).children).content);
            assert_eq!(text, b"content of node 1");

            // NULL content stays childless
            let empty = super::xmlNewChild(
                root,
                core::ptr::null_mut(),
                c"node2".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                core::ptr::null(),
            );
            assert!(!empty.is_null());
            assert!((*empty).children.is_null());

            crate::libxml2::xml::tree::free_doc(doc);
        }
    }

    /// xmlNewChild content is parsed as an ATTRIBUTE VALUE (upstream tree.c
    /// xmlNewChild -> xmlNewDocNode -> xmlNewElem -> xmlNodeParseAttValue):
    /// an EMPTY content adds NO text child (`<bar/>`, SimpleXML bug76712),
    /// character references are decoded (`a &#38; b` -> `a & b`, SimpleXML
    /// bug44478) and a declared general entity becomes an entity-ref child.
    /// The old raw text storage appended an empty text node for "" and kept
    /// the reference text verbatim.
    ///
    /// # Safety
    ///
    /// - doc/root/child are created and freed exactly once; the text child
    ///   content string is read while live.
    #[test]
    fn test_xml_new_child_parses_content_as_att_value() {
        unsafe {
            let doc = crate::libxml2::xml::tree::new_doc(
                c"1.0".as_ptr() as *const crate::libxml2::abi::types::xmlChar
            );
            assert!(!doc.is_null());
            let root = crate::libxml2::xml::tree::new_node(
                core::ptr::null_mut(),
                c"root".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );
            assert!(!root.is_null());
            crate::libxml2::xml::tree::doc_set_root_element(doc, root);

            // Empty content -> NO text child (upstream value[0] == 0 early
            // out); serializes as `<empty/>`.
            let e = super::xmlNewChild(
                root,
                core::ptr::null_mut(),
                c"empty".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                c"".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );
            assert!(!e.is_null());
            assert!(
                (*e).children.is_null(),
                "empty content must not add a text child"
            );

            // Character reference content is DECODED into the text child.
            let r = super::xmlNewChild(
                root,
                core::ptr::null_mut(),
                c"ref".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                c"a &#38; b".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );
            assert!(!r.is_null());
            assert!(!(*r).children.is_null());
            let txt = crate::libxml2::xml::string::xmlstr_to_bytes((*(*r).children).content);
            assert_eq!(txt, b"a & b");

            // A bare '&' (no terminating ';') consumes the '&' and keeps the
            // rest as text (upstream xmlNodeParseAttValue, "x & y" -> "x  y").
            let b = super::xmlNewChild(
                root,
                core::ptr::null_mut(),
                c"bare".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                c"x & y".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );
            assert!(!b.is_null());
            assert!(!(*b).children.is_null());
            let txt = crate::libxml2::xml::string::xmlstr_to_bytes((*(*b).children).content);
            assert_eq!(txt, b"x  y");

            crate::libxml2::xml::tree::free_doc(doc);
        }
    }

    /// Phase 14.3 Bug-2 regression: `xmlFreeProp` must not free a
    /// dict-interned attribute name. PHP's SimpleXML unset path
    /// (`sxe_unlink_node` -> `php_libxml_node_free` -> `xmlFreeProp`) frees an
    /// attribute whose name the parser interned in the document dictionary;
    /// the pre-fix `free_prop_impl` freed the interned string, and
    /// `xmlDictFree` at doc teardown freed it again (double free). Mirrors the
    /// PHP sequence: unlink the attribute, free it via `xmlFreeProp`, then
    /// free the document.
    ///
    /// # Safety
    ///
    /// - doc/dict/root/attr are built and freed exactly once; a double free
    ///   (the bug) aborts the test process under glibc tcache detection.
    #[test]
    fn test_xml_free_prop_preserves_dict_interned_attr_name() {
        unsafe {
            use crate::libxml2::abi::allocator::xmlMallocZero;
            use crate::libxml2::abi::structs::{_xmlAttr, _xmlNode};
            use core::mem::size_of;

            let dict = super::xmlDictCreate();
            assert!(!dict.is_null());
            let doc = crate::libxml2::xml::tree::new_doc(
                c"1.0".as_ptr() as *const crate::libxml2::abi::types::xmlChar
            );
            assert!(!doc.is_null());
            (*doc).dict = dict;
            let root = crate::libxml2::xml::tree::new_node(
                core::ptr::null_mut(),
                c"root".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );
            assert!(!root.is_null());
            crate::libxml2::xml::tree::doc_set_root_element(doc, root);

            // Intern the attribute name exactly as the dictNames parser does.
            let iname = super::xmlDictLookup(
                dict,
                c"id".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                -1,
            );
            assert!(!iname.is_null());

            // Build the attribute node with the borrowed dict-interned name
            // (mirrors parser_set_prop attribute creation).
            let attr = xmlMallocZero(size_of::<_xmlAttr>()) as *mut _xmlAttr;
            assert!(!attr.is_null());
            (*attr).type_ = crate::libxml2::abi::types::xmlElementType::XML_ATTRIBUTE_NODE as i32;
            (*attr).name = iname as *mut crate::libxml2::abi::types::xmlChar;
            (*attr).parent = root;
            (*attr).doc = doc;
            (*root).properties = attr;

            // PHP SimpleXML unset: xmlUnlinkNode(attr) then xmlFreeProp(attr).
            crate::libxml2::xml::tree::unlink_node(attr as *mut _xmlNode);
            crate::libxml2::abi::exports_tree::xmlFreeProp(attr);

            // Teardown: xmlDictFree reaches refcount 0 and frees the interned
            // string once. A pre-fix double free aborts here.
            crate::libxml2::xml::tree::free_doc(doc);
        }
    }

    /// `xmlNodeListGetString` over a list of elements only returns NULL, as
    /// libxml2 2.9.14's does (its result starts NULL and only text, CDATA
    /// and entity references append to it); SimpleXML casts that NULL to
    /// "" (ext/simplexml 027/028). A text list yields its text.
    ///
    /// # Safety
    ///
    /// - doc/root/person are built and freed exactly once; returned strings
    ///   are freed with `xmlFreeImpl`.
    #[test]
    fn test_nodelist_getstring_null_from_element_chain() {
        unsafe {
            let doc = crate::libxml2::xml::tree::new_doc(
                c"1.0".as_ptr() as *const crate::libxml2::abi::types::xmlChar
            );
            assert!(!doc.is_null());
            let root = crate::libxml2::xml::tree::new_node(
                core::ptr::null_mut(),
                c"people".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );
            assert!(!root.is_null());
            crate::libxml2::xml::tree::doc_set_root_element(doc, root);
            let person = crate::libxml2::abi::exports_tree::xmlNewTextChild(
                root,
                core::ptr::null_mut(),
                c"person".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                c"Joe".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );
            assert!(!person.is_null());
            super::xmlSetProp(
                person,
                c"gender".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                c"male".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );

            // An element list yields NULL.
            let s1 = crate::libxml2::abi::exports_treedump::xmlNodeListGetString(
                doc,
                (*root).children,
                1,
            );
            assert!(s1.is_null());

            // Text child list yields the element text.
            let s2 = crate::libxml2::abi::exports_treedump::xmlNodeListGetString(
                doc,
                (*person).children,
                1,
            );
            assert!(!s2.is_null());
            let b = crate::libxml2::xml::string::xmlstr_to_bytes(s2);
            assert_eq!(b, b"Joe");
            crate::libxml2::abi::allocator::xmlFreeImpl(s2 as *mut core::ffi::c_void);

            crate::libxml2::xml::tree::free_doc(doc);
        }
    }

    /// Phase 14.3 (simplexml S3 / ext/simplexml 008): with no structured
    /// handler, a failed XPath compile delivers the message VERBATIM to the
    /// generic channel — upstream xpath.c xmlXPathErrFmt sets
    /// `channel = xmlGenericError; data = xmlGenericErrorContext`, and
    /// xmlVRaiseError calls `channel(data, "%s", to->message)` because the
    /// generic channel is NOT one of the parser channels that trigger
    /// xmlFormatError's fragment stream (which would prefix "XPath error :").
    /// PHP installs a generic handler at request start (php_libxml_issue_
    /// warning), so the raw text "Invalid expression\n" must arrive alone;
    /// a pre-fix `GenericDelivery::Stream` reached PHP's handler with the
    /// fragment prefix and ext/simplexml 008 warned "XPath error : Invalid
    /// expression".
    ///
    /// # Safety
    ///
    /// - doc/ctxt are created and freed exactly once; `captured` lives on
    ///   the stack for the duration of the call; the generic handler slot is
    ///   restored to the default printer before the test ends.
    #[test]
    fn test_xpath_compile_error_verbatim_to_generic_channel() {
        use crate::libxml2::abi::callbacks::xmlGenericErrorFunc;
        use core::ffi::{c_char, c_void};

        // Serialized against the handler-slot tests in xml::globals (11.1-X)
        // and xml::errors: the generic handler slot is shared global state.
        let _guard = crate::libxml2::xml::globals::ERROR_HANDLER_TEST_LOCK.lock();
        unsafe {
            let mut captured: Vec<u8> = Vec::new();
            let captured_ptr = &mut captured as *mut Vec<u8> as *mut c_void;

            unsafe extern "C" fn record(ctx: *mut c_void, msg: *const c_char) {
                if msg.is_null() {
                    return;
                }
                let out = &mut *(ctx as *mut Vec<u8>);
                let bytes = std::ffi::CStr::from_ptr(msg).to_bytes();
                out.extend_from_slice(bytes);
            }

            super::xmlSetGenericErrorFunc(captured_ptr, Some(record as xmlGenericErrorFunc));

            let doc = crate::libxml2::xml::tree::new_doc(
                c"1.0".as_ptr() as *const crate::libxml2::abi::types::xmlChar
            );
            assert!(!doc.is_null());
            let ctxt = super::xmlXPathNewContext(doc);
            assert!(!ctxt.is_null());
            // No structured handler on the context (ctxt->error stays NULL)
            // so the generic channel is the delivery target.
            (*ctxt).error = None;

            let comp = crate::libxml2::xml::xpath::exports::xmlXPathCtxtCompile(
                ctxt,
                c"**".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );
            assert!(comp.is_null(), "`**` must fail to compile");

            assert_eq!(
                captured, b"Invalid expression\n",
                "generic channel must receive the raw message, no \"XPath error : \" prefix"
            );

            // Restore the generic handler slot to the default printer.
            super::xmlSetGenericErrorFunc(core::ptr::null_mut(), None);
            super::xmlXPathFreeContext(ctxt);
            crate::libxml2::xml::tree::free_doc(doc);
        }
    }

    /// Structured XPath errors as (code, message), for the context-list test.
    unsafe extern "C" fn xpath_error_sink(
        data: *mut core::ffi::c_void,
        err: *const crate::libxml2::abi::structs::_xmlError,
    ) {
        if data.is_null() || err.is_null() {
            return;
        }
        let out = unsafe { &mut *(data as *mut Vec<(std::os::raw::c_int, String)>) };
        let e = unsafe { &*err };
        let msg = if e.message.is_null() {
            String::new()
        } else {
            unsafe { std::ffi::CStr::from_ptr(e.message) }
                .to_string_lossy()
                .into_owned()
        };
        out.push((e.code, msg));
    }

    /// 2.9.14 xmlXPathNewContext leaves the context list unset (size and
    /// position -1), so a top-level position() or last() is an error, also
    /// after a location path, while predicates have their own list; a function
    /// call as a step does not compile. Codes and texts from php8.5.
    ///
    /// # Safety
    ///
    /// - doc/ctxt are created and freed here; `errors` outlives the context.
    #[test]
    fn test_xpath_context_list_unset_as_2_9_14() {
        let _guard = crate::libxml2::xml::globals::ERROR_HANDLER_TEST_LOCK.lock();
        unsafe {
            let src = b"<r><a/><a/></r>";
            let doc = super::xmlReadMemory(
                src.as_ptr().cast(),
                src.len() as std::os::raw::c_int,
                core::ptr::null(),
                core::ptr::null(),
                0,
            );
            assert!(!doc.is_null());
            let ctxt = super::xmlXPathNewContext(doc);
            assert!(!ctxt.is_null());
            assert_eq!(((*ctxt).contextSize, (*ctxt).proximityPosition), (-1, -1));
            (*ctxt).node = doc.cast();
            let mut errors: Vec<(std::os::raw::c_int, String)> = Vec::new();
            (*ctxt).userData = (&mut errors as *mut Vec<(std::os::raw::c_int, String)>).cast();
            (*ctxt).error = Some(xpath_error_sink);
            for (expr, want) in [
                ("position()", (1214, "Invalid context position\n")),
                ("last()", (1213, "Invalid context size\n")),
                ("count(/r/a) + last()", (1213, "Invalid context size\n")),
                (
                    "count(r/a) + position()",
                    (1214, "Invalid context position\n"),
                ),
                ("r/a[2]/position()", (1207, "Invalid expression\n")),
            ] {
                errors.clear();
                let c = std::ffi::CString::new(expr).unwrap();
                let obj = super::xmlXPathEvalExpression(c.as_ptr().cast(), ctxt);
                assert!(obj.is_null(), "{expr} must fail");
                assert_eq!(
                    errors.first().map(|(c, m)| (*c, m.as_str())),
                    Some(want),
                    "{expr}"
                );
            }
            errors.clear();
            let c = c"count(//a[position() = last()])";
            let obj = super::xmlXPathEvalExpression(c.as_ptr().cast(), ctxt);
            assert!(!obj.is_null());
            assert_eq!((*obj).floatval, 1.0);
            assert!(errors.is_empty());
            super::xmlXPathFreeObject(obj);
            super::xmlXPathFreeContext(ctxt);
            crate::libxml2::xml::tree::free_doc(doc);
        }
    }

    /// Phase 14.3 (simplexml S7 / bug63575): node/document copies must NOT
    /// carry the source `_private` — upstream xmlStaticCopyNode zeroes the
    /// new node and xmlCopyNamespaceList never copies _private. PHP keys its
    /// wrapper registrations on `_private` (php_libxml_node_ptr), so a
    /// copied subtree that inherits the original's registrations binds the
    /// clone to the ORIGINAL document: SimpleXML root-element clone
    /// (xmlCopyDoc) then resolved XPath and mutations into the original's
    /// tree. The copy must look UNREGISTERED.
    ///
    /// # Safety
    ///
    /// - doc/root/marker are created and freed exactly once within the test;
    ///   pointers are asserted non-NULL before dereference.
    #[test]
    fn test_copies_do_not_carry_private() {
        unsafe {
            let doc = crate::libxml2::xml::tree::new_doc(
                c"1.0".as_ptr() as *const crate::libxml2::abi::types::xmlChar
            );
            assert!(!doc.is_null());
            let root = crate::libxml2::xml::tree::new_node(
                core::ptr::null_mut(),
                c"a".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );
            assert!(!root.is_null());
            crate::libxml2::xml::tree::doc_set_root_element(doc, root);

            // PHP-style registration marker on the SOURCE node.
            let marker: usize = 0x5A5A;
            (*root)._private = marker as *mut core::ffi::c_void;

            // xmlCopyDoc: the new root must be unregistered.
            let cdoc = super::xmlCopyDoc(doc, 1);
            assert!(!cdoc.is_null());
            let croot = (*cdoc).children;
            assert!(!croot.is_null());
            assert!(
                (*croot)._private.is_null(),
                "xmlCopyDoc must not carry the source node _private"
            );
            assert_eq!(
                (*root)._private as usize,
                marker,
                "source _private is untouched"
            );
            crate::libxml2::xml::tree::free_doc(cdoc);

            // xmlDocCopyNode into the same doc: the copy must be unregistered.
            let copy = crate::libxml2::abi::exports_treedump::xmlDocCopyNode(root, doc, 1);
            assert!(!copy.is_null());
            assert!(
                (*copy)._private.is_null(),
                "xmlDocCopyNode must not carry the source node's _private"
            );
            // The detached copy owns a duplicated name string: free it
            // directly, then the document.
            super::xmlFreeNode(copy);
            crate::libxml2::xml::tree::free_doc(doc);
        }
    }

    /// The C-extension-function bridge must expose the invoked function's
    /// LOCAL name and namespace URI on `ctxt->context->function` /
    /// `functionURI` for the duration of the call, and restore the previous
    /// values afterwards (upstream xpath.c xmlXPathCompOpEval, XPATH_OP_
    /// FUNCTION). PHP registers ONE trampoline for every custom-namespace
    /// XPath function and dispatches to the PHP closure from those two
    /// fields — without them the dom/xsl php:function callbacks dereference
    /// garbage (SP-14.3.6-dom O1: return_dom_node_from_xpath /
    /// registerPhpFunctionNS / gh22077 segv).
    ///
    /// # Safety
    ///
    /// - doc/ctxt/result are created and freed exactly once; the callback
    ///   reads only the two fields the bridge must set.
    #[test]
    fn test_c_xpath_function_bridge_exposes_function_and_uri() {
        unsafe {
            use crate::libxml2::xml::xpath::exports::{xmlXPathNewString, xmlXPathValuePush};
            use crate::libxml2::xml::xpath::parser_context::XmlXPathParserContext;
            use std::os::raw::{c_char, c_int};

            /// Mirrors PHP's dom_xpath_ext_fetch_intern: read the function
            /// identity the invoker set on the context.
            unsafe extern "C" fn capture_identity(ctxt: *mut core::ffi::c_void, _nargs: c_int) {
                let pc = ctxt as *mut XmlXPathParserContext;
                let ctx = (*pc).context;
                assert!(!ctx.is_null());
                let name = (*ctx).function;
                let uri = (*ctx).functionURI;
                assert!(!name.is_null());
                let name_s = std::ffi::CStr::from_ptr(name as *const c_char)
                    .to_string_lossy()
                    .into_owned();
                let uri_s = if uri.is_null() {
                    "(null)".to_string()
                } else {
                    std::ffi::CStr::from_ptr(uri as *const c_char)
                        .to_string_lossy()
                        .into_owned()
                };
                let out = std::ffi::CString::new(format!("{}@{}", name_s, uri_s)).unwrap();
                let obj =
                    xmlXPathNewString(out.as_ptr() as *const crate::libxml2::abi::types::xmlChar);
                assert!(!obj.is_null());
                assert_eq!(xmlXPathValuePush(ctxt, obj), 0);
            }

            let doc = crate::libxml2::xml::tree::new_doc(
                c"1.0".as_ptr() as *const crate::libxml2::abi::types::xmlChar
            );
            assert!(!doc.is_null());
            let ctxt = super::xmlXPathNewContext(doc);
            assert!(!ctxt.is_null());

            super::xmlXPathRegisterNs(
                ctxt,
                c"t".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                c"urn:t".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            );
            super::xmlXPathRegisterFuncNS(
                ctxt,
                c"capture".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                c"urn:t".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                Some(capture_identity),
            );

            let res = super::xmlXPathEvalExpression(
                c"t:capture()".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                ctxt,
            );
            assert!(!res.is_null());
            let s = crate::libxml2::xml::string::xmlstr_to_bytes((*res).stringval);
            assert_eq!(
                s, b"capture@urn:t",
                "bridge must set context->function (local name) and ->functionURI (ns)"
            );
            super::xmlXPathFreeObject(res);
            super::xmlXPathFreeContext(ctxt);
            crate::libxml2::xml::tree::free_doc(doc);
        }
    }

    /// UPSTREAM-PARITY (xpath.c xmlXPathNsLookup): the context's
    /// `namespaces[0..nsNr]` array is consulted before the registered
    /// prefixes, for that evaluation only. PHP's DOMXPath::query passes the
    /// context node's in-scope namespaces this way; a later query without
    /// them, or with registerNodeNamespaces off, resolves against the
    /// registered prefixes alone (the values are /usr/bin/php8.5's).
    ///
    /// # Safety
    ///
    /// - doc and ctxt are created and freed exactly once; every pointer is
    ///   asserted non-NULL before it is dereferenced.
    #[test]
    fn test_xpath_namespace_array_lasts_one_evaluation() {
        use crate::libxml2::abi::callbacks::xmlGenericErrorFunc;
        use crate::libxml2::abi::structs::_xmlXPathContext;
        use core::ffi::{c_char, c_int, c_void};
        let _guard = crate::libxml2::xml::globals::ERROR_HANDLER_TEST_LOCK.lock();
        unsafe {
            unsafe extern "C" fn discard(_ctx: *mut c_void, _msg: *const c_char) {}
            super::xmlSetGenericErrorFunc(
                core::ptr::null_mut(),
                Some(discard as xmlGenericErrorFunc),
            );
            let xml = b"<r xmlns:q=\"urn:q\"><q:x/></r>";
            let doc = super::xmlReadMemory(
                xml.as_ptr().cast(),
                xml.len() as c_int,
                core::ptr::null(),
                core::ptr::null(),
                0,
            );
            assert!(!doc.is_null());
            let root = (*doc).children;
            assert!(!root.is_null() && !(*root).nsDef.is_null());
            let ctxt = super::xmlXPathNewContext(doc);
            assert!(!ctxt.is_null());
            (*ctxt).error = None;
            (*ctxt).node = root;
            let mut in_scope = [(*root).nsDef];
            let count = |ctxt: *mut _xmlXPathContext| -> Option<f64> {
                let obj = super::xmlXPathEvalExpression(c"count(q:x)".as_ptr().cast(), ctxt);
                if obj.is_null() {
                    return None;
                }
                let n = (*obj).floatval;
                super::xmlXPathFreeObject(obj);
                Some(n)
            };

            (*ctxt).namespaces = in_scope.as_mut_ptr();
            (*ctxt).nsNr = 1;
            assert_eq!(count(ctxt), Some(1.0));
            (*ctxt).namespaces = core::ptr::null_mut();
            (*ctxt).nsNr = 0;
            assert_eq!(count(ctxt), None, "q is undefined without the array");

            assert_eq!(
                super::xmlXPathRegisterNs(ctxt, c"q".as_ptr().cast(), c"urn:other".as_ptr().cast()),
                0
            );
            (*ctxt).namespaces = in_scope.as_mut_ptr();
            (*ctxt).nsNr = 1;
            assert_eq!(count(ctxt), Some(1.0), "the array wins over nsHash");
            (*ctxt).namespaces = core::ptr::null_mut();
            (*ctxt).nsNr = 0;
            assert_eq!(count(ctxt), Some(0.0), "the registered binding is back");

            super::xmlSetGenericErrorFunc(core::ptr::null_mut(), None);
            super::xmlXPathFreeContext(ctxt);
            super::xmlFreeDoc(doc);
        }
    }

    /// libxml2 2.9.14 xpath.c xmlXPathCompOpEval and
    /// xmlXPathNodeCollectAndTest: an unknown function is the generic
    /// "xmlXPathCompOpEval: function NAME not found" and then the
    /// structured "Unregistered function"; a function prefix with no
    /// namespace is the generic message alone; an undefined prefix in a
    /// name test is "Undefined namespace prefix", without the prefix (the
    /// messages PHP's DOMXPath shows under /usr/bin/php8.5).
    ///
    /// # Safety
    ///
    /// - doc and ctxt are created and freed exactly once; the captures live
    ///   on the stack for the whole test; both handler slots are reset
    ///   before it ends.
    #[test]
    fn test_xpath_function_and_prefix_errors_as_2_9_14() {
        use crate::libxml2::abi::callbacks::{xmlGenericErrorFunc, xmlStructuredErrorFunc};
        use crate::libxml2::abi::structs::_xmlError;
        use core::ffi::{c_char, c_int, c_void};
        let _guard = crate::libxml2::xml::globals::ERROR_HANDLER_TEST_LOCK.lock();
        unsafe {
            // The generic channel is called as `channel(ctx, "%s", msg)`.
            unsafe extern "C" fn generic(ctx: *mut c_void, fmt: *const c_char, msg: *const c_char) {
                let out = &mut *(ctx as *mut Vec<Vec<u8>>);
                assert_eq!(std::ffi::CStr::from_ptr(fmt).to_bytes(), b"%s");
                out.push(std::ffi::CStr::from_ptr(msg).to_bytes().to_vec());
            }
            unsafe extern "C" fn structured(ctx: *mut c_void, err: *const _xmlError) {
                let out = &mut *(ctx as *mut Vec<(c_int, Vec<u8>)>);
                let msg = std::ffi::CStr::from_ptr((*err).message).to_bytes().to_vec();
                out.push(((*err).code, msg));
            }
            let mut gen_seen: Vec<Vec<u8>> = Vec::new();
            let mut str_seen: Vec<(c_int, Vec<u8>)> = Vec::new();
            // The handlers write through these; the test reads through them
            // too, so no reference is held across a call.
            let gp: *mut Vec<Vec<u8>> = &mut gen_seen;
            let sp: *mut Vec<(c_int, Vec<u8>)> = &mut str_seen;
            super::xmlSetGenericErrorFunc(
                gp.cast(),
                Some(core::mem::transmute::<
                    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char),
                    xmlGenericErrorFunc,
                >(generic)),
            );
            super::xmlSetStructuredErrorFunc(sp.cast(), Some(structured as xmlStructuredErrorFunc));
            let xml = b"<r><a/></r>";
            let doc = super::xmlReadMemory(
                xml.as_ptr().cast(),
                xml.len() as c_int,
                core::ptr::null(),
                core::ptr::null(),
                0,
            );
            assert!(!doc.is_null());
            let ctxt = super::xmlXPathNewContext(doc);
            assert!(!ctxt.is_null());
            (*ctxt).error = None;
            let run = |expr: &core::ffi::CStr| {
                (*gp).clear();
                (*sp).clear();
                let obj = super::xmlXPathEvalExpression(expr.as_ptr().cast(), ctxt);
                assert!(obj.is_null(), "{expr:?} must fail");
                ((*gp).clone(), (*sp).clone())
            };
            let unknown_func = super::XPATH_UNKNOWN_FUNC_ERROR + super::XML_XPATH_EXPRESSION_OK;
            let undef_prefix = super::XPATH_UNDEF_PREFIX_ERROR + super::XML_XPATH_EXPRESSION_OK;
            assert_eq!(
                run(c"count(//a) + foo(1)"),
                (
                    vec![b"xmlXPathCompOpEval: function foo not found\n".to_vec()],
                    vec![(unknown_func, b"Unregistered function\n".to_vec())]
                )
            );
            assert_eq!(
                run(c"p:foo()"),
                (
                    vec![
                        b"xmlXPathCompOpEval: function foo bound to undefined prefix p\n".to_vec()
                    ],
                    vec![]
                )
            );
            assert_eq!(
                run(c"//p:a"),
                (
                    vec![],
                    vec![(undef_prefix, b"Undefined namespace prefix\n".to_vec())]
                )
            );
            super::xmlSetStructuredErrorFunc(core::ptr::null_mut(), None);
            super::xmlSetGenericErrorFunc(core::ptr::null_mut(), None);
            super::xmlXPathFreeContext(ctxt);
            super::xmlFreeDoc(doc);
        }
    }
}
