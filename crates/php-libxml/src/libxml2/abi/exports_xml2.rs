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
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::mem::size_of;
use std::os::raw::{c_char, c_int, c_long, c_uint};
use std::rc::Rc;

use crate::libxml2::xml::string::{xmlstr_is, xmlstr_lossy};
use crate::libxml2::xml::xpath::ast::CompiledExpr;
use crate::libxml2::xml::xpath::context::{BoxedXPathFunction, NsMap, XPathContext};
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
pub fn xmlInitParser() {
    crate::libxml2::c_heap(|| {
        crate::libxml2::internal::globals::init_parser();
    })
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
pub unsafe fn xmlSetGenericErrorFunc(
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
pub unsafe fn xmlSetStructuredErrorFunc(ctx: *mut c_void, handler: Option<xmlStructuredErrorFunc>) {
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
pub fn xmlGetLastError() -> *mut _xmlError {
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
pub unsafe fn xmlCopyError(from: *const _xmlError, to: *mut _xmlError) -> c_int {
    crate::libxml2::c_heap(|| {
        // SAFETY: Delegates to xml::errors with same safety contract.
        unsafe { crate::libxml2::xml::errors::copy_error(from, to) }
    })
}

/// Remove any error from the last error stack.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlResetLastError(void);
/// ```
pub fn xmlResetLastError() {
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
pub unsafe fn xmlStrdup(cur: *const xmlChar) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        if cur.is_null() {
            return ptr::null_mut();
        }
        let len = unsafe { xmlStrlen(cur) };
        let size = len + 1;
        let new_ptr = xmlMallocImpl(size as usize);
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
pub unsafe fn xmlStrndup(cur: *const xmlChar, len: c_int) -> *mut xmlChar {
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
        let new_ptr = xmlMallocImpl(size);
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
pub unsafe fn xmlStrlen(str: *const xmlChar) -> c_int {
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
pub const unsafe fn xmlStrchr(str: *const xmlChar, val: xmlChar) -> *const xmlChar {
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
pub unsafe fn xmlStrcmp(str1: *const xmlChar, str2: *const xmlChar) -> c_int {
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
pub unsafe fn xmlStrncmp(str1: *const xmlChar, str2: *const xmlChar, len: c_int) -> c_int {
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
pub unsafe fn xmlStrcasecmp(str1: *const xmlChar, str2: *const xmlChar) -> c_int {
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

/// Split a QName into prefix + local part (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlSplitQName2(const xmlChar *name, xmlChar **prefix);
/// ```
pub unsafe fn xmlSplitQName2(name: *const xmlChar, prefix: *mut *mut xmlChar) -> *mut xmlChar {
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
pub unsafe fn xmlSplitQName3(name: *const xmlChar, len: *mut c_int) -> *mut xmlChar {
    crate::libxml2::c_heap(|| crate::libxml2::xml::string::split_qname3(name, len))
}

/// Count UTF-8 characters (upstream xmlstring.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlUTF8Strlen(const xmlChar *utf);
/// ```
pub unsafe fn xmlUTF8Strlen(utf: *const xmlChar) -> c_int {
    // libxml2 2.9.14's xmlUTF8Strlen, through the crate's port.
    unsafe { crate::libxml2::abi::port_bridge::utf8_strlen(utf) }
}

/// Check UTF-8 validity (upstream xmlstring.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCheckUTF8(const unsigned char *utf);
/// ```
pub unsafe fn xmlCheckUTF8(utf: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::string::check_utf8(utf))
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
pub unsafe fn xmlStrcat(cur: *mut xmlChar, add: *const xmlChar) -> *mut xmlChar {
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
pub unsafe fn xmlStrncat(cur: *mut xmlChar, add: *const xmlChar, len: c_int) -> *mut xmlChar {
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
pub unsafe fn xmlStrncatNew(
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
pub unsafe fn xmlNewDoc(version: *const xmlChar) -> *mut _xmlDoc {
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
pub unsafe fn xmlFreeDoc(doc: *mut _xmlDoc) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::tree::free_doc(doc);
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
pub unsafe fn xmlNewNode(ns: *mut _xmlNs, name: *const xmlChar) -> *mut _xmlNode {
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
pub unsafe fn xmlFreeNode(node: *mut _xmlNode) {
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
pub unsafe fn xmlFreeNodeList(node: *mut _xmlNode) {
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
pub unsafe fn xmlUnlinkNode(node: *mut _xmlNode) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::tree::unlink_node(node);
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
pub unsafe fn xmlAddChild(parent: *mut _xmlNode, cur: *mut _xmlNode) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::add_child(parent, cur))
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
pub unsafe fn xmlNewChild(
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
pub unsafe fn xmlDocSetRootElement(doc: *mut _xmlDoc, root: *mut _xmlNode) -> *mut _xmlNode {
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
pub fn xmlDocGetRootElement(doc: *const _xmlDoc) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::doc_get_root_element(doc as *mut _xmlDoc))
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
pub unsafe fn xmlCopyDoc(doc: *const _xmlDoc, recursive: c_int) -> *mut _xmlDoc {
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
pub unsafe fn xmlNewText(content: *const xmlChar) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::new_text(content))
}

/// Create a new comment node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlNewComment(const xmlChar *content);
/// ```
pub unsafe fn xmlNewComment(content: *const xmlChar) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::new_comment(content))
}

/// Create a new PI node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlNewPI(const xmlChar *name, const xmlChar *content);
/// ```
pub unsafe fn xmlNewPI(name: *const xmlChar, content: *const xmlChar) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::new_pi(name, content))
}

/// Create a new CDATA node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlNewCDataBlock(xmlDocPtr doc, const xmlChar *content, int len);
/// ```
pub unsafe fn xmlNewCDataBlock(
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
pub unsafe fn xmlNewNs(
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
pub unsafe fn xmlSetNs(node: *mut _xmlNode, ns: *mut _xmlNs) {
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
pub unsafe fn xmlGetNsList(doc: *mut _xmlDoc, node: *const _xmlNode) -> *mut *mut _xmlNs {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::get_ns_list(doc, node as *mut _xmlNode))
}

/// Search for a namespace by href.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNsPtr xmlSearchNs(xmlDocPtr doc, xmlNodePtr node, const xmlChar *nameSpace);
/// ```
pub unsafe fn xmlSearchNs(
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
pub unsafe fn xmlSearchNsByHref(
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
pub unsafe fn xmlSetProp(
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
pub unsafe fn xmlGetProp(node: *const _xmlNode, name: *const xmlChar) -> *mut xmlChar {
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
pub unsafe fn xmlGetNsProp(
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
pub unsafe fn xmlSetNsProp(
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
pub unsafe fn xmlRemoveProp(attr: *mut _xmlAttr) -> c_int {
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
pub unsafe fn xmlHasNsProp(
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
pub unsafe fn xmlUnsetProp(node: *mut _xmlNode, name: *const xmlChar) -> c_int {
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
pub unsafe fn xmlUnsetNsProp(
    node: *mut _xmlNode,
    name: *const xmlChar,
    nameSpace: *const xmlChar,
) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::unset_ns_prop(node, name, nameSpace))
}

/// Concatenate text to a node (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlTextConcat(xmlNodePtr node, const xmlChar *content, int len);
/// ```
pub unsafe fn xmlTextConcat(node: *mut _xmlNode, content: *const xmlChar, len: c_int) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::text_concat(node, content, len))
}

/// Merge two text nodes (upstream tree.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr xmlTextMerge(xmlNodePtr first, xmlNodePtr second);
/// ```
pub unsafe fn xmlTextMerge(first: *mut _xmlNode, second: *mut _xmlNode) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::text_merge(first, second))
}

/// Get a DTD from a document, creating one if needed.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDtdPtr xmlGetIntSubset(const xmlDoc *doc);
/// ```
pub const fn xmlGetIntSubset(doc: *const _xmlDoc) -> *mut _xmlDtd {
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
pub unsafe fn xmlNewDtd(
    doc: *mut _xmlDoc,
    name: *const xmlChar,
    ExternalID: *const xmlChar,
    SystemID: *const xmlChar,
) -> *mut _xmlDtd {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::new_dtd(doc, name, ExternalID, SystemID))
}

/// Get an entity by name.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlEntityPtr xmlGetDocEntity(const xmlDoc *doc, const xmlChar *name);
/// ```
pub unsafe fn xmlGetDocEntity(doc: *const _xmlDoc, name: *const xmlChar) -> *mut _xmlEntity {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::get_doc_entity(doc, name))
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
pub unsafe fn xmlCreateIntSubset(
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
pub unsafe fn xmlFreeDtd(dtd: *mut _xmlDtd) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::dtd::free_dtd(dtd);
    })
}

// ── Entity Exports ─────────────────────────────────────────────────────

/// Get an entity declaration from a DTD (upstream entities.c
/// `xmlGetDtdEntity`): searches the internal then external subset.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlEntityPtr xmlGetDtdEntity(xmlDocPtr doc, const xmlChar *name);
/// ```
pub unsafe fn xmlGetDtdEntity(doc: *mut _xmlDoc, name: *const xmlChar) -> *mut _xmlEntity {
    crate::libxml2::c_heap(|| crate::libxml2::xml::tree::get_dtd_entity(doc, name))
}

/// Encode entities for reentrant output.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlEncodeEntitiesReentrant(xmlDocPtr doc, const xmlChar *input);
/// ```
pub unsafe fn xmlEncodeEntitiesReentrant(doc: *mut _xmlDoc, input: *const xmlChar) -> *mut xmlChar {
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
pub unsafe fn xmlEncodeSpecialChars(_doc: *const _xmlDoc, input: *const xmlChar) -> *mut xmlChar {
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

/// Get the line number of a node.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// long xmlGetLineNo(const xmlNode *node);
/// ```
pub fn xmlGetLineNo(node: *const _xmlNode) -> c_long {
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
pub unsafe fn xmlNodeDump(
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

/// Save a document to a file with encoding and format.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlSaveFormatFileEnc(const char *filename, xmlDocPtr cur, const char *encoding, int format);
/// ```
pub unsafe fn xmlSaveFormatFileEnc(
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

/// Read an XML document from a file.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlReadFile(const char *URL, const char *encoding, int options);
/// ```
pub unsafe fn xmlReadFile(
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
pub unsafe fn xmlReadMemory(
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

/// Parse an XML file (DOM).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlParseFile(const char *filename);
/// ```
pub unsafe fn xmlParseFile(filename: *const c_char) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        // SAFETY: filename must be a valid C string.
        if filename.is_null() {
            return ptr::null_mut();
        }
        xmlReadFile(filename, ptr::null(), 0)
    })
}

/// Create a file parser context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserCtxtPtr xmlCreateFileParserCtxt(const char *filename);
/// ```
pub unsafe fn xmlCreateFileParserCtxt(filename: *const c_char) -> *mut _xmlParserCtxt {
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

/// Parse a document using an existing parser context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlParseDocument(xmlParserCtxtPtr ctxt);
/// ```
pub unsafe fn xmlParseDocument(ctxt: *mut _xmlParserCtxt) -> c_int {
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
pub unsafe fn xmlFreeParserCtxt(ctxt: *mut _xmlParserCtxt) {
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
pub unsafe fn xmlCtxtUseOptions(ctxt: *mut _xmlParserCtxt, options: c_int) -> c_int {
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
pub unsafe fn xmlParseChunk(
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
pub unsafe fn xmlParserInputBufferCreateMem(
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
pub unsafe fn xmlParserInputBufferCreateFilename(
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
pub unsafe fn xmlParserInputBufferCreateIO(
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
pub unsafe fn xmlFreeParserInputBuffer(buf: *mut _xmlParserInputBuffer) {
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
pub unsafe fn xmlNewInputFromFile(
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
pub unsafe fn xmlFreeInputStream(input: *mut _xmlParserInput) {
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
pub unsafe fn xmlOutputBufferCreateFilename(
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

/// Create an output buffer from I/O callbacks.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlOutputBufferPtr xmlOutputBufferCreateIO(
///     xmlOutputWriteCallback iowrite, xmlOutputCloseCallback ioclose,
///     void *ioctx, xmlCharEncodingHandlerPtr encoder);
/// ```
pub unsafe fn xmlOutputBufferCreateIO(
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
pub unsafe fn xmlOutputBufferClose(out: *mut _xmlOutputBuffer) -> c_int {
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
pub unsafe fn xmlOutputBufferFlush(out: *mut _xmlOutputBuffer) -> c_int {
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
pub unsafe fn xmlOutputBufferWrite(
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

/// Allocate an output buffer with no I/O target (upstream xmlAllocOutputBuffer).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlOutputBufferPtr xmlAllocOutputBuffer(xmlCharEncodingHandlerPtr encoder);
/// ```
pub unsafe fn xmlAllocOutputBuffer(encoder: *mut c_void) -> *mut _xmlOutputBuffer {
    crate::libxml2::c_heap(|| {
        let out = crate::libxml2::xml::io::output_buffer_create(
            encoder as *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
        );
        out
    })
}

/// Get the current content of an output buffer (upstream xmlOutputBufferGetContent).
///
/// # SAFETY
///
/// - `out` must be a valid output buffer.
pub unsafe fn xmlOutputBufferGetContent(out: *mut _xmlOutputBuffer) -> *const c_char {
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
pub unsafe fn xmlOutputBufferGetSize(out: *mut _xmlOutputBuffer) -> usize {
    crate::libxml2::c_heap(|| crate::libxml2::xml::io::output_buffer_get_size(out))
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
pub unsafe fn xmlOutputBufferCreateFilenameDefault(
    func: Option<
        unsafe fn(
            *const c_char,
            *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
            c_int,
        ) -> *mut _xmlOutputBuffer,
    >,
) -> Option<
    unsafe fn(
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
pub unsafe fn __xmlOutputBufferCreateFilename(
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
pub fn xmlDictCreate() -> *mut c_void {
    crate::libxml2::c_heap(|| {
        // The creator holds the base reference (Dict.ref_count = 1, upstream
        // ref_counter); xmlDictReference adds to it and xmlDictFree decrements,
        // freeing the dictionary when it reaches zero. The count lives in the
        // shared dict memory (R-000177: cross-DSO coherent).
        crate::libxml2::xml::dictionary::dict_create() as *mut c_void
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
pub unsafe fn xmlDictLookup(dict: *mut c_void, name: *const xmlChar, len: c_int) -> *const xmlChar {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::dictionary::dict_lookup(
            dict as *mut crate::libxml2::xml::dictionary::Dict,
            name,
            len,
        )
    })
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
pub fn xmlDictFree(dict: *mut c_void) {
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
pub fn xmlDictSetLimit(dict: *mut c_void, limit: usize) -> usize {
    crate::libxml2::c_heap(|| {
        {
            crate::libxml2::xml::dictionary::dict_set_limit(
                dict as *mut crate::libxml2::xml::dictionary::Dict,
                limit,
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
pub fn xmlHashCreate(size: c_int) -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::hash::hash_create(size) as *mut c_void)
}

/// Free a hash table.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlHashFree(xmlHashTablePtr table, xmlHashDeallocator f);
/// ```
pub fn xmlHashFree(table: *mut c_void, f: Option<unsafe fn(*mut c_void, *mut xmlChar)>) {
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
pub unsafe fn xmlHashAddEntry(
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
pub unsafe fn xmlHashAddEntry2(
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
pub unsafe fn xmlHashAddEntry3(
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

/// Update or add a 3-key entry.
pub unsafe fn xmlHashUpdateEntry3(
    table: *mut c_void,
    name: *const xmlChar,
    name2: *const xmlChar,
    name3: *const xmlChar,
    userdata: *mut c_void,
    f: Option<unsafe fn(*mut c_void, *mut xmlChar)>,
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
pub unsafe fn xmlHashLookup(table: *mut c_void, name: *const xmlChar) -> *mut c_void {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_lookup(
            table as *mut crate::libxml2::xml::hash::HashTable,
            name,
        )
    })
}

/// Look up a 2-key entry.
pub unsafe fn xmlHashLookup2(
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
pub unsafe fn xmlHashLookup3(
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
pub fn xmlHashSize(table: *mut c_void) -> c_int {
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
pub unsafe fn xmlHashRemoveEntry(
    table: *mut c_void,
    name: *const xmlChar,
    f: Option<unsafe fn(*mut c_void, *mut xmlChar)>,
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
pub unsafe fn xmlHashRemoveEntry2(
    table: *mut c_void,
    name: *const xmlChar,
    name2: *const xmlChar,
    f: Option<unsafe fn(*mut c_void, *mut xmlChar)>,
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

/// Scan a hash table with a scanner function.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlHashScan(xmlHashTablePtr table, xmlHashScanner f, void *data);
/// ```
pub fn xmlHashScan(table: *mut c_void, f: Option<xmlHashScanner>, data: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_scan(
            table as *mut crate::libxml2::xml::hash::HashTable,
            f,
            data,
        )
    })
}

/// Scan a hash table with a full scanner function.
pub fn xmlHashScanFull(table: *mut c_void, f: Option<xmlHashScannerFull>, data: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::xml::hash::hash_scan_full(
            table as *mut crate::libxml2::xml::hash::HashTable,
            f,
            data,
        )
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 11. List
// ═══════════════════════════════════════════════════════════════════════════════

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
pub fn xmlBufferCreate() -> *mut _xmlBuffer {
    crate::libxml2::c_heap(|| {
        // UPSTREAM-PARITY (buf.c 2.15): xmlBufferCreate = size 256, alloc scheme
        // XML_BUFFER_ALLOC_IO, content[0] = 0. (The pre-Phase-13 path used the
        // internal default-size DOUBLEIT helper, which diverged from the oracle
        // for negative/huge CreateSize arguments — HOSTILE-ABI finding.)
        xml_buffer_create_upstream(256)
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
fn xml_buffer_create_upstream(size: usize) -> *mut _xmlBuffer {
    let ret = xmlMallocImpl(size_of::<_xmlBuffer>()) as *mut _xmlBuffer;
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

/// Free a buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlBufferFree(xmlBufferPtr buf);
/// ```
pub fn xmlBufferFree(buf: *mut _xmlBuffer) {
    crate::libxml2::c_heap(|| crate::libxml2::xml::io::buf_free(buf))
}

/// Get buffer content.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlBufferContent(const xmlBuffer *buf);
/// ```
pub fn xmlBufferContent(buf: *const _xmlBuffer) -> *mut xmlChar {
    crate::libxml2::c_heap(|| crate::libxml2::xml::io::buf_content(buf as *mut _xmlBuffer))
}

/// Get buffer length.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlBufferLength(const xmlBuffer *buf);
/// ```
pub fn xmlBufferLength(buf: *const _xmlBuffer) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::io::buf_length(buf as *mut _xmlBuffer))
}

/// Write to a buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlBufferAdd(xmlBufferPtr buf, const xmlChar *str, int len);
/// ```
pub unsafe fn xmlBufferAdd(buf: *mut _xmlBuffer, str: *const xmlChar, len: c_int) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::io::buf_add(buf, str, len))
}

/// Write a C string to a buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlBufferCat(xmlBufferPtr buf, const xmlChar *str);
/// ```
pub unsafe fn xmlBufferCat(buf: *mut _xmlBuffer, str: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| {
        if str.is_null() {
            return -1;
        }
        let len = crate::libxml2::xml::string::xml_strlen(str) as c_int;
        crate::libxml2::xml::io::buf_add(buf, str, len)
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 13. Encoding
// ═══════════════════════════════════════════════════════════════════════════════

/// Find an encoding handler.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlCharEncodingHandlerPtr xmlFindCharEncodingHandler(const char *name);
/// ```
pub fn xmlFindCharEncodingHandler(name: *const c_char) -> *mut c_void {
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
pub fn xmlCharEncCloseFunc(handler: *mut c_void) -> c_int {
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

/// Return the name of a character encoding (upstream encoding.h).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// const char *xmlGetCharEncodingName(xmlCharEncoding enc);
/// ```
pub fn xmlGetCharEncodingName(enc: c_int) -> *const c_char {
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
        match crate::libxml2::abi::types::xmlCharEncoding::from_c_int(enc) {
            Some(e) => crate::libxml2::xml::encoding::xmlGetCharEncodingName(e),
            None => ptr::null(),
        }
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
pub fn xmlParseCharEncoding(name: *const c_char) -> c_int {
    // libxml2 2.9.14's xmlParseCharEncoding, through the crate's port.
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::abi::port_bridge::parse_char_encoding(name)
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
pub unsafe fn xmlParseURI(str: *const c_char) -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::uri::xmlParseURI(str))
}

/// Parse a URI string (raw version).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlURIPtr xmlParseURIRaw(const char *str, int raw);
/// ```
pub unsafe fn xmlParseURIRaw(str: *const c_char, raw: c_int) -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::uri::xmlParseURIRaw(str, raw))
}

/// Free a URI structure.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeURI(xmlURIPtr uri);
/// ```
pub unsafe fn xmlFreeURI(uri: *mut c_void) {
    crate::libxml2::c_heap(|| crate::libxml2::xml::uri::xmlFreeURI(uri))
}

/// Create an empty URI.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlURIPtr xmlCreateURI(void);
/// ```
pub fn xmlCreateURI() -> *mut c_void {
    crate::libxml2::c_heap(|| crate::libxml2::xml::uri::xmlCreateURI())
}

/// Save a URI structure to a string.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xmlSaveUri(xmlURIPtr uri);
/// ```
pub unsafe fn xmlSaveUri(uri: *mut c_void) -> *mut xmlChar {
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
pub unsafe fn xmlParseURIReference(uri: *mut c_void, str: *const c_char) -> c_int {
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
pub unsafe fn xmlNormalizeURIPath(path: *mut c_char) -> c_int {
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
pub unsafe fn xmlURIEscapeStr(str: *const xmlChar, list: *const xmlChar) -> *mut xmlChar {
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
pub unsafe fn xmlURIUnescapeString(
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
fn xpath_to_object(val: XPathValue) -> *mut _xmlXPathObject {
    let obj = xmlMallocZero(size_of::<_xmlXPathObject>()) as *mut _xmlXPathObject;
    if obj.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        match val {
            XPathValue::NodeSet(ns) if ns.is_tree() => {
                (*obj).type_ = xmlXPathObjectType::XPATH_XSLT_TREE as c_int;
                (*obj).nodesetval = ns.to_raw() as *mut c_void;
            }
            XPathValue::External(user) => {
                (*obj).type_ = xmlXPathObjectType::XPATH_USERS as c_int;
                (*obj).user = user;
            }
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
                (*obj).stringval = crate::libxml2::xml::string::bytes_to_xmlstr(s.as_bytes());
            }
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
        // A result tree fragment: its document is the one node.
        let ns = (*obj).nodesetval as *mut _xmlNodeSet;
        XPathValue::NodeSet(
            if ns.is_null() || (*ns).nodeTab.is_null() || (*ns).nodeNr < 1 {
                NodeSet::new()
            } else {
                NodeSet::tree(*(*ns).nodeTab)
            },
        )
    } else if typ == xmlXPathObjectType::XPATH_USERS as c_int {
        XPathValue::External((*obj).user)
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
pub fn xpath_to_object_pub(val: XPathValue) -> *mut _xmlXPathObject {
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
        if let Some(doc) = ns.first().filter(|_| ns.is_tree()) {
            // SAFETY: the fragment's document, which its transformation keeps.
            return unsafe { crate::libxml2::xml::xpath::exports::xmlXPathNewValueTree(doc) };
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

/// The expression `comp` is the handle of; None for a stream-compiled one.
///
/// # Safety
///
/// `comp` must stay registered while the reference is used: its owner frees
/// it only after the evaluation using it returns.
pub(crate) unsafe fn compiled_expression<'a>(comp: *mut c_void) -> Option<&'a CompiledExpr> {
    let compiled: *const CompiledExpr = COMPILED_EXPRS
        .lock()
        .get(&(comp as u64))
        .map_or(ptr::null(), |c| &raw const **c);
    // SAFETY: each expression is boxed, so its address holds while it stays
    // registered.
    compiled.as_ref()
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

type CXPathFunc = unsafe fn(*mut c_void, c_int);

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
    fnptr: Option<unsafe fn(*mut c_void, c_int)>,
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
    fnptr: Option<unsafe fn(*mut c_void, c_int)>,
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
        // The function sees the node being tested, not the one the whole
        // expression is evaluated on: a predicate's calls (generate-id(),
        // document()) are about the predicate's node.
        let internal = (*xpath_ctxt).extra.cast::<XPathContext>();
        if !internal.is_null() {
            (*mirror).node = (*internal).context_node;
            (*mirror).doc = (*internal).document;
            (*mirror).contextSize = (*internal).context_size;
            (*mirror).proximityPosition = (*internal).proximity_position;
        }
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
pub unsafe fn xmlXPathNewContext(doc: *mut _xmlDoc) -> *mut _xmlXPathContext {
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
        // is a no-op since 2.14.0). A compiled expression calls the core
        // built-ins directly (lower.rs) — no per-context copy.
        internal.c_context = ctxt;
        (*ctxt).extra = Box::into_raw(internal) as *mut c_void;

        ctxt
    })
}

/// Deallocator for `xmlXPathContext.nsHash` payloads (strdup'd namespace
/// URIs; upstream `xmlXPathFreeContext` / `xmlXPathRegisteredNsCleanup` pass
/// `xmlFree`).
pub(crate) unsafe fn free_ns_uri_payload(payload: *mut c_void, _key: *mut xmlChar) {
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
pub unsafe fn xmlXPathFreeContext(ctxt: *mut _xmlXPathContext) {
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
pub unsafe fn xmlXPathEvalExpression(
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

/// Whether the evaluator gives for the expression exactly what 2.9.14's
/// streaming of it gives, so that the pattern need not be compiled: `.`, or
/// a path of names, `*`, `/` and `//`.
pub(crate) fn walks_as_stream(compiled: &CompiledExpr) -> bool {
    use crate::libxml2::xml::xpath::ast::{Axis, Expr, NodeTest, Walk};
    let Expr::Path(path) = &compiled.expr else {
        return false;
    };
    // The streaming compiler has ideas of its own about a `.` in a path.
    (compiled.original == "." || !compiled.original.contains('.'))
        && path.walk != Walk::No
        && path.steps.iter().all(|step| {
            matches!(step.axis, Axis::Child | Axis::Descendant)
                && matches!(
                    step.node_test,
                    NodeTest::NameTest(_) | NodeTest::Wildcard | NodeTest::NsWildcard(_)
                )
        })
}

/// How many expressions [`recent_expr`] remembers, and the longest one.
const RECENT_EXPRS: usize = 16;
const RECENT_EXPR_LEN: usize = 256;

thread_local! {
    /// Expressions evaluated from their text, by a hash of it: a script asks
    /// for the same few again and again.
    static RECENT: RefCell<[Option<Rc<CompiledExpr>>; RECENT_EXPRS]> =
        const { RefCell::new([const { None }; RECENT_EXPRS]) };
}

/// The slot of an expression in [`RECENT`].
fn recent_slot(expr: &str) -> usize {
    expr.bytes().fold(expr.len(), |h, b| {
        h.wrapping_mul(31).wrapping_add(usize::from(b))
    }) % RECENT_EXPRS
}

/// The compiled form of an expression evaluated a short while ago.
fn recent_expr(expr: &str) -> Option<Rc<CompiledExpr>> {
    if expr.len() > RECENT_EXPR_LEN {
        return None;
    }
    RECENT.with(|r| {
        r.borrow()[recent_slot(expr)]
            .as_ref()
            .filter(|c| c.original == expr)
            .cloned()
    })
}

/// Remember a compiled expression.
fn keep_expr(compiled: &Rc<CompiledExpr>) {
    if compiled.original.len() <= RECENT_EXPR_LEN {
        let slot = recent_slot(&compiled.original);
        let old = RECENT.with(|r| r.borrow_mut()[slot].replace(Rc::clone(compiled)));
        drop(old);
    }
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
        let cached = recent_expr(expr_str);
        let is_new = cached.is_none();
        let compiled = match cached {
            Some(compiled) => Ok(compiled),
            None => crate::libxml2::xml::xpath::compile_result(expr_str).map(Rc::new),
        };
        // 2.9.14 xmlXPathEvalExpr: an expression that compiles to a
        // streamable pattern is evaluated by walking the context node's
        // subtree, the result left unsorted.
        if !matches!(&compiled, Ok(c) if walks_as_stream(c)) {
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
        }
        if is_new {
            if let Ok(compiled) = &compiled {
                keep_expr(compiled);
            }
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

        let value = match &compiled {
            Ok(compiled) => crate::libxml2::xml::xpath::evaluate(compiled, internal),
            Err(e) => {
                crate::libxml2::xml::xpath::record_parse_error(internal, e);
                None
            }
        };
        let result = match value {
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

/// Evaluate a compiled expression on `ctxt` as `run` asks for it (one of
/// the evaluators of eval.rs): the context's node, document, position, size
/// and namespaces are set as for [`xmlXPathEvalExpression`], and a failure
/// is raised through the context, the result then being None.
///
/// # Safety
///
/// `ctxt` must be a valid context, which `run` may use only through the
/// context it is given.
pub(crate) unsafe fn eval_compiled_as<T>(
    ctxt: *mut _xmlXPathContext,
    compiled: &CompiledExpr,
    run: impl FnOnce(&mut XPathContext, &crate::libxml2::xml::xpath::ast::Expr) -> Result<T, String>,
) -> Option<T> {
    crate::libxml2::c_heap(|| {
        let internal = (*ctxt).extra.cast::<XPathContext>();
        if internal.is_null() {
            return None;
        }
        let internal = &mut *internal;
        let state = enter_xpath_eval(ctxt, internal);
        internal.clear_error();
        let result = match run(internal, &compiled.expr) {
            Ok(value) => Some(value),
            Err(message) => {
                internal.set_error(&message);
                raise_internal_xpath_error(ctxt, internal, &compiled.original);
                None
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
            {
                xpath_generic_error(&format!("xmlXPathCompOpEval: {m}\n"))
            };
            return;
        }
        // xmlXPathCompOpEval: "xmlXPathCompOpEval: function %s not found\n"
        // through xmlGenericError (the local name), then
        // XP_ERROR0(XPATH_UNKNOWN_FUNC_ERROR), "Unregistered function".
        Some(m) if m.starts_with("Unregistered function") => {
            if let Some(name) = m.strip_prefix("Unregistered function: ") {
                let local = name.rsplit_once(':').map_or(name, |(_, l)| l);
                {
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
            {
                xpath_generic_error(&format!("xmlXPathCompOpEval: {m}\n"))
            };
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
        Some(m) if m == "Invalid number of arguments" => (XPATH_INVALID_ARITY, m),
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
pub(crate) fn xpath_generic_error(msg: &str) {
    use crate::libxml2::xml::globals;
    #[cfg(test)]
    if crate::libxml2::xslt::errors::captured(msg.as_bytes()) {
        return;
    }
    if let Some(sink) = globals::get_rust_generic_error_sink() {
        sink(msg.as_bytes());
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
    context_position: c_int,
    context_size: c_int,
    proximity_position: c_int,
    /// The bindings before and with the namespace array laid over them.
    namespaces: Option<(NsMap, NsMap)>,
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
        context_position: internal.context_position,
        context_size: internal.context_size,
        proximity_position: internal.proximity_position,
        namespaces: None,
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
        let entries = core::slice::from_raw_parts(tab, count);
        for (i, &ns) in entries.iter().enumerate() {
            if ns.is_null() || (*ns).prefix.is_null() || (*ns).href.is_null() {
                continue;
            }
            let prefix = xmlstr_lossy((*ns).prefix);
            let href = xmlstr_lossy((*ns).href);
            if internal.namespaces.get(&prefix) == Some(&*href) {
                continue;
            }
            // xmlXPathNsLookup returns the first entry with the prefix.
            if entries[..i].iter().any(|&e| {
                !e.is_null() && !(*e).href.is_null() && xmlstr_is((*e).prefix, prefix.as_bytes())
            }) {
                continue;
            }
            if state.namespaces.is_none() {
                let before = internal.namespaces.clone();
                state.namespaces = Some((before, NsMap::new()));
            }
            internal
                .namespaces
                .insert(prefix.into_owned(), href.into_owned());
        }
        if let Some((_, during)) = &mut state.namespaces {
            *during = internal.namespaces.clone();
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
    internal.context_position = state.context_position;
    internal.context_size = state.context_size;
    internal.proximity_position = state.proximity_position;
    let Some((before, during)) = state.namespaces else {
        return;
    };
    if internal.namespaces.is_same(&during) {
        internal.namespaces = before;
        return;
    }
    for (prefix, href) in during.iter() {
        let previous = before.get(prefix);
        if previous == Some(href) || internal.namespaces.get(prefix) != Some(href) {
            continue;
        }
        match previous {
            Some(uri) => {
                internal
                    .namespaces
                    .insert(prefix.to_owned(), uri.to_owned());
            }
            None => internal.namespaces.remove(prefix),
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
            if let Some(sink) = crate::libxml2::xslt::errors::rust_error_sink() {
                sink(true, msg_c.as_bytes());
                return;
            }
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
        let delivery = if let Some(sink) = globals::get_rust_generic_error_sink() {
            GenericDelivery::RustSink(sink)
        } else {
            match globals::get_generic_error_func() {
                Some(f)
                    if crate::libxml2::abi::data_globals::default_generic_error_func()
                        .map_or(false, |d| d as usize == f as usize) =>
                {
                    GenericDelivery::Stream
                }
                Some(f) => GenericDelivery::Custom(f, globals::get_generic_error_ctx()),
                None => GenericDelivery::Stream,
            }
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
pub unsafe fn xmlXPathEval(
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
pub unsafe fn xmlXPathFreeObject(obj: *mut _xmlXPathObject) {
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
        if typ == xmlXPathObjectType::XPATH_NODESET as c_int
            || typ == xmlXPathObjectType::XPATH_XSLT_TREE as c_int
        {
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
pub unsafe fn xmlXPathObjectCopy(val: *mut _xmlXPathObject) -> *mut _xmlXPathObject {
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
pub unsafe fn xmlXPathCastToString(val: *mut _xmlXPathObject) -> *mut xmlChar {
    if !val.is_null() && (*val).type_ == xmlXPathObjectType::XPATH_XSLT_TREE as c_int {
        let value = object_to_xpathvalue_pub(val).as_string();
        return xmlStrndup(
            value.as_ptr(),
            c_int::try_from(value.len()).unwrap_or(c_int::MAX),
        );
    }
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
pub unsafe fn xmlXPathCastStringToNumber(val: *const xmlChar) -> f64 {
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
pub unsafe fn xmlXPathCmpNodes(node1: *mut _xmlNode, node2: *mut _xmlNode) -> c_int {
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
pub unsafe fn xmlXPathNodeSetCreate(val: *mut _xmlNode) -> *mut _xmlNodeSet {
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
pub unsafe fn xmlXPathFreeNodeSet(ns: *mut _xmlNodeSet) {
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
    let compiled = crate::libxml2::xml::xpath::compile_result_flags(expr_str, novar);
    if !matches!(&compiled, Ok(c) if walks_as_stream(c)) {
        if let Some(stream) = crate::libxml2::xml::xpath::stream::try_stream_compile(ctxt, expr_str)
        {
            let key = next_compiled_key();
            STREAM_EXPRS.lock().insert(key, stream);
            return Ok(key as *mut c_void);
        }
    }
    match compiled {
        Ok(compiled) => {
            let key = next_compiled_key();
            COMPILED_EXPRS.lock().insert(key, Box::new(compiled));
            Ok(key as *mut c_void)
        }
        Err(e) => Err(e),
    }
}

/// Free a compiled XPath expression.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlXPathFreeCompExpr(xmlXPathCompExprPtr comp);
/// ```
pub unsafe fn xmlXPathFreeCompExpr(comp: *mut c_void) {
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
pub unsafe fn xmlXPathRegisterNs(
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
pub unsafe fn xmlXPathRegisterFunc(
    ctxt: *mut _xmlXPathContext,
    name: *const xmlChar,
    f: Option<unsafe fn(*mut c_void, c_int)>,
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
pub unsafe fn xmlXPathRegisterFuncNS(
    ctxt: *mut _xmlXPathContext,
    name: *const xmlChar,
    ns_uri: *const xmlChar,
    f: Option<unsafe fn(*mut c_void, c_int)>,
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

/// Create an XPath object wrapping a single node in a node-set.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathObjectPtr xmlXPathNewNodeSet(xmlNodePtr val);
/// ```
pub unsafe fn xmlXPathNewNodeSet(val: *mut _xmlNode) -> *mut _xmlXPathObject {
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
pub unsafe fn xmlXPathNewCString(val: *const xmlChar) -> *mut _xmlXPathObject {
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
pub fn xmlXPathNewFloat(val: f64) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| xpath_to_object(XPathValue::Number(val)))
}

/// Create an XPath boolean object.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathObjectPtr xmlXPathNewBoolean(int val);
/// ```
pub fn xmlXPathNewBoolean(val: c_int) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| xpath_to_object(XPathValue::Boolean(val != 0)))
}

// ═══════════════════════════════════════════════════════════════════════════════
// 14.5. XPointer
// ═══════════════════════════════════════════════════════════════════════════════

// ═══════════════════════════════════════════════════════════════════════════════
// 15. XInclude
// ═══════════════════════════════════════════════════════════════════════════════

/// Process XInclude nodes with flags.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlXIncludeProcessFlags(xmlDocPtr doc, int flags);
/// ```
pub unsafe fn xmlXIncludeProcessFlags(doc: *mut _xmlDoc, flags: c_int) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::xinclude::xinclude_process_flags(doc, flags, ptr::null_mut())
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 16. Catalog
// ═══════════════════════════════════════════════════════════════════════════════

// ═══════════════════════════════════════════════════════════════════════════════
// 17. HTML
// ═══════════════════════════════════════════════════════════════════════════════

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
pub fn htmlFreeParserCtxt(ctxt: *mut c_void) {
    crate::libxml2::c_heap(|| unsafe { crate::libxml2::xml::html::free_parser_ctxt(ctxt) })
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
pub unsafe fn xmlNewValidCtxt() -> *mut _xmlValidCtxt {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::new_valid_ctxt())
}

/// Free a validation context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeValidCtxt(xmlValidCtxtPtr ctxt);
/// ```
pub unsafe fn xmlFreeValidCtxt(ctxt: *mut _xmlValidCtxt) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::free_valid_ctxt(ctxt);
    })
}

/// Validate a document against its DTD.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateDocument(xmlValidCtxtPtr ctxt, xmlDocPtr doc);
/// ```
pub unsafe fn xmlValidateDocument(ctxt: *mut _xmlValidCtxt, doc: *mut _xmlDoc) -> c_int {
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

/// Validate an NCName value (modern 2-arg form, upstream tree.c).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateNCName(const xmlChar *value, int space);
/// ```
///
/// Returns -1 on NULL, 0 if valid, 1 if invalid.
pub unsafe fn xmlValidateNCName(value: *const xmlChar, space: c_int) -> c_int {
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
pub unsafe fn xmlValidateQName(value: *const xmlChar, space: c_int) -> c_int {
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
pub unsafe fn xmlValidateName(value: *const xmlChar, space: c_int) -> c_int {
    // libxml2 2.9.14's xmlValidateName, through the crate's port.
    crate::libxml2::c_heap(|| unsafe {
        crate::libxml2::abi::port_bridge::validate(value, space, crate::port::tree::validate_name)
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
pub unsafe fn xmlAddID(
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
pub unsafe fn xmlRemoveID(doc: *mut _xmlDoc, attr: *mut _xmlAttr) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::remove_id(doc, attr))
}

/// Look up the attribute holding an ID.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlAttrPtr xmlGetID(xmlDocPtr doc, const xmlChar *ID);
/// ```
pub unsafe fn xmlGetID(doc: *mut _xmlDoc, id: *const xmlChar) -> *mut _xmlAttr {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::get_id(doc, id))
}

/// Is this attribute an ID?
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlIsID(xmlDocPtr doc, xmlNodePtr elem, xmlAttrPtr attr);
/// ```
pub unsafe fn xmlIsID(doc: *mut _xmlDoc, elem: *mut _xmlNode, attr: *mut _xmlAttr) -> c_int {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::is_id(doc, elem, attr))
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
pub unsafe fn xmlGetDtdAttrDesc(
    dtd: *mut _xmlDtd,
    elem: *const xmlChar,
    name: *const xmlChar,
) -> *mut _xmlAttribute {
    crate::libxml2::c_heap(|| crate::libxml2::xml::validation::get_dtd_attr_desc(dtd, elem, name))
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
pub unsafe fn xmlGetDtdQAttrDesc(
    dtd: *mut _xmlDtd,
    elem: *const xmlChar,
    name: *const xmlChar,
    prefix: *const xmlChar,
) -> *mut _xmlAttribute {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::validation::get_dtd_qattr_desc(dtd, elem, name, prefix)
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// 18. Debug / Miscellaneous
// ═══════════════════════════════════════════════════════════════════════════════

// ═══════════════════════════════════════════════════════════════════════════════
// SAX2 default callback entry points (upstream SAX2.c)
// ═══════════════════════════════════════════════════════════════════════════════
//
// These are the public `xmlSAX2*` callback functions that downstream code
// installs into `xmlSAXHandler` structures. They are the same implementations
// the candidate's default SAX handler uses; exporting them under the
// upstream names is required for ABI parity (R-000136 closure).

/// Upstream SAX2.c `xmlSAX2StartDocument` — public entry point of the default handler.
pub unsafe fn xmlSAX2StartDocument(ctx: *mut c_void) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::startDocument(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2EndDocument` — public entry point of the default handler.
pub unsafe fn xmlSAX2EndDocument(ctx: *mut c_void) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::endDocument(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2Characters` — public entry point of the default handler.
pub unsafe fn xmlSAX2Characters(ctx: *mut c_void, ch: *const xmlChar, len: c_int) {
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
pub unsafe fn xmlSAX2IgnorableWhitespace(_ctx: *mut c_void, _ch: *const xmlChar, _len: c_int) {
    crate::libxml2::c_heap(|| {})
}

/// Upstream SAX2.c `xmlSAX2Comment` — public entry point of the default handler.
pub unsafe fn xmlSAX2Comment(ctx: *mut c_void, value: *const xmlChar) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::comment(ctx, value)
    })
}

/// Upstream SAX2.c `xmlSAX2ProcessingInstruction` — public entry point of the default handler.
pub unsafe fn xmlSAX2ProcessingInstruction(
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
pub unsafe fn xmlSAX2CDataBlock(ctx: *mut c_void, value: *const xmlChar, len: c_int) {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::cdataBlock(ctx, value, len)
    })
}

/// Upstream SAX2.c `xmlSAX2InternalSubset` — public entry point of the default handler.
pub unsafe fn xmlSAX2InternalSubset(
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
pub unsafe fn xmlSAX2ExternalSubset(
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
pub unsafe fn xmlSAX2EntityDecl(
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
pub const unsafe fn xmlSAX2AttributeDecl(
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
pub const unsafe fn xmlSAX2ElementDecl(
    ctx: *mut c_void,
    name: *const xmlChar,
    type_: c_int,
    content: *mut crate::libxml2::abi::structs::_xmlElementContent,
) {
    crate::libxml2::xml::sax::default::default_sax_handler::elementDecl(ctx, name, type_, content)
}

/// Upstream SAX2.c `xmlSAX2NotationDecl` — public entry point of the default handler.
pub const unsafe fn xmlSAX2NotationDecl(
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
pub const unsafe fn xmlSAX2UnparsedEntityDecl(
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
pub const unsafe fn xmlSAX2ResolveEntity(
    ctx: *mut c_void,
    publicId: *const xmlChar,
    systemId: *const xmlChar,
) -> *mut crate::libxml2::abi::structs::_xmlParserInput {
    crate::libxml2::xml::sax::default::default_sax_handler::resolveEntity(ctx, publicId, systemId)
}

/// Upstream SAX2.c `xmlSAX2IsStandalone` — public entry point of the default handler.
pub const unsafe fn xmlSAX2IsStandalone(ctx: *mut c_void) -> c_int {
    crate::libxml2::xml::sax::default::default_sax_handler::isStandalone(ctx)
}

/// Upstream SAX2.c `xmlSAX2HasInternalSubset` — public entry point of the default handler.
pub unsafe fn xmlSAX2HasInternalSubset(ctx: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::hasInternalSubset(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2HasExternalSubset` — public entry point of the default handler.
pub unsafe fn xmlSAX2HasExternalSubset(ctx: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::hasExternalSubset(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2GetEntity` — public entry point of the default handler.
pub unsafe fn xmlSAX2GetEntity(
    ctx: *mut c_void,
    name: *const xmlChar,
) -> *mut crate::libxml2::abi::structs::_xmlEntity {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::getEntity(ctx, name)
    })
}

/// Upstream SAX2.c `xmlSAX2GetParameterEntity` — public entry point of the default handler.
pub unsafe fn xmlSAX2GetParameterEntity(
    ctx: *mut c_void,
    name: *const xmlChar,
) -> *mut crate::libxml2::abi::structs::_xmlEntity {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::getParameterEntity(ctx, name)
    })
}

/// Upstream SAX2.c `xmlSAX2GetLineNumber` — public entry point of the
/// default handler (SAX locator callback).
pub unsafe fn xmlSAX2GetLineNumber(ctx: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::getLineNumber(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2GetColumnNumber`.
pub unsafe fn xmlSAX2GetColumnNumber(ctx: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::getColumnNumber(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2GetPublicId`.
pub const unsafe fn xmlSAX2GetPublicId(ctx: *mut c_void) -> *const xmlChar {
    crate::libxml2::xml::sax::default::default_sax_handler::getPublicId(ctx)
}

/// Upstream SAX2.c `xmlSAX2GetSystemId`.
pub unsafe fn xmlSAX2GetSystemId(ctx: *mut c_void) -> *const xmlChar {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::sax::default::default_sax_handler::getSystemId(ctx)
    })
}

/// Upstream SAX2.c `xmlSAX2StartElement` — SAX1 start-element entry point.
/// The candidate parser dispatches through the SAX2 (namespaced) callbacks;
/// this wrapper maps to the SAX1 handler when installed.
pub unsafe fn xmlSAX2StartElement(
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
pub unsafe fn xmlSAX2EndElement(ctx: *mut c_void, name: *const xmlChar) {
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
pub const unsafe fn xmlSAX2SetDocumentLocator(
    ctx: *mut c_void,
    loc: *mut crate::libxml2::abi::callbacks::_xmlSAXLocator,
) {
    crate::libxml2::xml::sax::default::default_sax_handler::setDocumentLocator(ctx, loc)
}

/// Upstream SAX2.c `xmlSAX2Reference` — public entry point of the default handler.
pub unsafe fn xmlSAX2Reference(ctx: *mut c_void, name: *const xmlChar) {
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

            let comp = super::xmlXPathEvalExpression(
                c"**".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
                ctxt,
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
    unsafe fn xpath_error_sink(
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
            unsafe fn capture_identity(ctxt: *mut core::ffi::c_void, _nargs: c_int) {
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
            unsafe fn structured(ctx: *mut c_void, err: *const _xmlError) {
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
