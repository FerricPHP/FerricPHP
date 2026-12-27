// Derived from libxml2 2.15.3 buf.c, tree.c and xmlstring.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_buffer.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! C ABI exports for the buffer family — xmlBuf* / xmlBuffer* / xmlCharStr*
//! (upstream buf.c, tree.c, xmlstring.c, 2.15.3).
//!
//! In 2.15 `xmlBuf` and `xmlBuffer` are the same C struct (typedef xmlBuffer
//! xmlBuf), but the candidate mirrors them as two distinct structs
//! (`_xmlBuffer` with `{content, use_, size, alloc, contentIO}` and `_xmlBuf`
//! with `{content, use_, size, alloc, error, buffer, io}`). The `xmlBuf*`
//! exports therefore operate on the `_xmlBuf` fields directly, allocating
//! through the candidate allocator (`xmlMalloc`/`xmlFree`), exactly as
//! upstream manipulates `buf->content`/`buf->use`/`buf->size`.
//!
//! # Upstream contract
//!
//! Parity target is upstream `buf.c` and `tree.c` (libxml2 2.15.3): the
//! `xmlBuf*`/`xmlBuffer*`/`xmlCharStr*` entry points with the exact upstream
//! signatures from `buf.h` and `tree.h`. R-000165 (11.1-O) closed the
//! buffer-family gaps in the subsystem census.
//!
//! # Conceptual behavior
//!
//! This module implements the buffer ABI: content accessors, appends, shrinks,
//! dumps, node-content extraction and the deprecated `xmlBuffer*` wrappers.
//! In 2.15 `xmlBuf` and `xmlBuffer` are the same C struct upstream, but the
//! candidate mirrors them as two distinct structs (`_xmlBuffer` vs `_xmlBuf`)
//! and operates on the matching field set — see the header notes above.
//!
//! # Ownership & safety invariants
//!
//! Buffers are caller-owned: `xmlBufferCreate`/`xmlBufCreate` results are
//! freed with `xmlBufferFree`/`xmlBufFree`; `xmlBufferDetach` transfers the
//! content pointer to the caller (caller frees with `xmlFree`); returned
//! content pointers are borrowed and valid until the next mutation
//! (OWNERSHIP_ATLAS section 1). All internal allocation goes through
//! `xmlMalloc`/`xmlFree` so the xml allocator domain holds.
//!
//! # Historical quirks & epochs
//!
//! `xmlBuffer` is the deprecated 1.x-era struct; `xmlBuf` superseded it in the
//! 2.9 era (upstream keeps both in the ABI — HISTORY.md records the 2.0 ABI
//! break and the modern 2.10+ epoch). R-000165: the buffer family was part of
//! the 65-symbol export gap closed in 11.1-X.
//!
//! # Deliberate oddities
//!
//! The two-struct mirror (where upstream aliases one typedef) is a deliberate
//! candidate-internal split: the field layouts differ (`_xmlBuf` carries
//! error/buffer/io), and keeping them distinct keeps the Rust accessors honest
//! about which fields exist.
//!
//! # Proving courts
//!
//! The OWNERSHIP and TREE-STRUCTURE court families exercise the buffer
//! surface; the WRITER-001 probe (writer-family-probe.c) drives buffers
//! through the writer and requires byte-identical output; DSO-LOADER resolves
//! every export.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to unify `_xmlBuffer` and `_xmlBuf` into one
//! struct because upstream typedefs them together — but the candidate field
//! sets genuinely differ, and conflating them would make the `xmlBuf*`
//! accessors read the wrong offsets (the R-000129 layout-defect class).
//! Another shortcut — returning raw byte counts from append calls — is the
//! WRITER-001 lesson (R-000151): write returns are encoder-dependent.

#![allow(
    missing_docs,
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals
)]

// SAFETY-SCOPE: EXPORT-BUFFER-MECHANICAL-001
// (11.1-Z.3 proof scope, classified-generated) — this module is the
// mechanical extern-"C" export surface: every `unsafe` block in it is
// the documented indirection/registry-access pattern whose validity
// rests on the upstream C contract, and the exported signatures are
// machine-measured by the ABI-FUNCTION-SIGNATURE and DSO-LOADER
// courts and the C-API differential probes. The safety contract of
// each export is stated in its own doc comment; this scope covers the
// mechanical wrappers' unsafe blocks.

use std::os::raw::{c_char, c_int, c_void};

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::structs::{_xmlBuf, _xmlBuffer, _xmlNode, _xmlNs};
use crate::libxml2::abi::types::{
    xmlChar, xmlElementType, XML_ERR_ARGUMENT, XML_ERR_NO_MEMORY, XML_ERR_OK,
};
use crate::libxml2::xml::io;
use crate::libxml2::xml::tree;

// ── libc FILE* plumbing for xmlBufferDump ───────────────────────────────
//
// The FILE* is opaque at the ABI boundary and is passed as *mut c_void.
// fwrite(3) is declared here rather than pulled from the libc crate so the
// dependency stays explicit; `stdout` is the libc data symbol used by
// upstream's `if (file == NULL) file = stdout;` fallback.

extern "C" {
}

// ═══════════════════════════════════════════════════════════════════════════════
// 1. xmlBuf operations (modern replacement, tree.h)
// ═══════════════════════════════════════════════════════════════════════════════







// ═══════════════════════════════════════════════════════════════════════════════
// 2. xmlBuffer operations (deprecated, tree.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// Append a zero-terminated C string to a buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlBufferCCat(xmlBuffer *buf, const char *str);
/// ```
///
/// buf.c 2.15: forwards to `xmlBufferAdd(buf, (const xmlChar *) str, -1)`,
/// returning XML_ERR_ARGUMENT when `buf` or `str` is NULL, XML_ERR_OK on
/// success (including the empty string), and XML_ERR_NO_MEMORY when growth
/// fails.
///
/// # SAFETY
///
/// - `buf` must be a valid pointer to a `_xmlBuffer` (or NULL).
/// - `str` must be a valid NUL-terminated C string (or NULL).
pub unsafe fn xmlBufferCCat(buf: *mut _xmlBuffer, str: *const c_char) -> c_int {
    crate::libxml2::c_heap(|| {
        if buf.is_null() || str.is_null() {
            return XML_ERR_ARGUMENT;
        }
        let ret = io::buf_cat(buf, str as *const xmlChar);
        if ret < 0 {
            XML_ERR_NO_MEMORY
        } else {
            XML_ERR_OK
        }
    })
}






// ═══════════════════════════════════════════════════════════════════════════════
// 3. xmlChar string duplication (xmlstring.h)
// ═══════════════════════════════════════════════════════════════════════════════


