// Derived from libxml2 2.15.3 hash.c and dict.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_hash.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors.
//   libxml2: Copyright (C) 2003-2012 Daniel Veillard. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND LicenseRef-libxml2-dict-list AND (MIT OR Apache-2.0)
//! exports_hash — family closure (11.1-I). Filled by workstream.
//!
//! C ABI exports for the libxml2 hash-table and dictionary families:
//! `xmlHashAdd`, `xmlHashAdd2`, `xmlHashAdd3`, `xmlHashCopySafe`,
//! `xmlHashDefaultDeallocator`, `xmlHashQLookup`, `xmlHashQLookup2`,
//! `xmlHashQLookup3`, `xmlHashScan3`, `xmlHashScanFull3` and
//! `xmlDictCleanup`, `xmlDictOwns`, `xmlDictQLookup`, `xmlDictReference`.
//!
//! The public `xmlHashTable` / `xmlDict` types are opaque (`*mut c_void` at
//! the ABI boundary); they are cast to the internal
//! `crate::libxml2::xml::hash::HashTable` and `crate::libxml2::xml::dictionary::Dict`.
//!
//! # UPSTREAM-PARITY
//!
//! All semantics follow upstream libxml2 2.15
//! (`oracle/historical/src/libxml2-2.15.0/hash.c` and `dict.c`).
//!
//! # Upstream contract
//!
//! Parity target is upstream `hash.c` and `dict.c` (libxml2 2.15.3,
//! SRC-LIBXML2-2.15.0-HASH-C / SRC-LIBXML2-2.15.0-DICT-C) with the signatures
//! of `hash.h`/`dict.h`. The public `xmlHashTable`/`xmlDict` types are opaque;
//! this module casts them to the internal `crate::libxml2::xml::hash::HashTable` and
//! `crate::libxml2::xml::dictionary::Dict`.
//!
//! # Conceptual behavior
//!
//! This module implements the hash-table and dictionary export surface:
//! add/update/lookup/scan/copy with the Q-variants (qualified-name lookups),
//! deallocators, and the dict lifecycle (`xmlDictCreate*`, `xmlDictReference`,
//! `xmlDictOwns`, `xmlDictQLookup`, `xmlDictCleanup`). The internal engines
//! hold the semantics; the exports translate the opaque-handle ABI.
//!
//! # Ownership & safety invariants
//!
//! Hash tables and dicts are caller-owned (freed with `xmlHashFree`/
//! `xmlDictFree`); values stored in a hash are owned per the deallocator the
//! caller installed at creation. Dict lookups return borrowed strings stable
//! for the dicts lifetime — freeing the dict invalidates them (OWNERSHIP_ATLAS
//! section 3). `xmlDictReference` adds a caller-owned reference counted
//! against `xmlDictFree`.
//!
//! # Historical quirks & epochs
//!
//! The dict subsystem was hardened during the security epoch: SEC-0008 records
//! CVE-2015-7497 (commit `6360a31a`, 2015-11-20, heap buffer overflow in
//! `xmlDictComputeFastQKey`), and the hash/dict ABI has been stable since the
//! 2.6 era. The HIST-SURFACE-EPOCH court family covers this surface.
//!
//! # Deliberate oddities
//!
//! `xmlDictCleanup` is a deliberate no-op (R-000138 family: upstreams own
//! body is empty after lazy init); `xmlDictReference` on NULL returns NULL
//! exactly like upstream. QLookup with NULL prefix is the unqualified lookup
//! path, matching upstreams prefix==NULL fast path.
//!
//! # Proving courts
//!
//! The HIST-SURFACE-EPOCH court family plus the DSO-LOADER and
//! HEADER-COMPILE courts cover this module; the dict/hash unit tests
//! in `src/xml/dictionary` and `src/xml/hash` run under cargo test.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to return the internal Rust object as the
//! handle — the opaque `*mut c_void` casts exist because upstream hides these
//! structs; exposing them would break the ABI for consumers that pass handles
//! between the candidate and code compiled against the headers. Dropping the
//! QLookup fast paths would change qualified-name resolution order that
//! downstream XPath consumers depend on.

#![allow(
    missing_docs,
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals
)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

// SAFETY-SCOPE: EXPORT-HASH-MECHANICAL-001
// (11.1-Z.3 proof scope, classified-generated) — this module is the
// mechanical extern-"C" export surface: every `unsafe` block in it is
// the documented indirection/registry-access pattern whose validity
// rests on the upstream C contract, and the exported signatures are
// machine-measured by the ABI-FUNCTION-SIGNATURE and DSO-LOADER
// courts and the C-API differential probes. The safety contract of
// each export is stated in its own doc comment; this scope covers the
// mechanical wrappers' unsafe blocks.

use core::ffi::c_void;
use std::os::raw::c_int;

use crate::libxml2::abi::types::xmlChar;

// ═══════════════════════════════════════════════════════════════════════════════
// Shared Helpers
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// xmlHashAdd / xmlHashAdd2 / xmlHashAdd3
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// xmlHashCopySafe
// ═══════════════════════════════════════════════════════════════════════════════


// ═══════════════════════════════════════════════════════════════════════════════
// xmlHashDefaultDeallocator
// ═══════════════════════════════════════════════════════════════════════════════


// ═══════════════════════════════════════════════════════════════════════════════
// xmlHashQLookup / xmlHashQLookup2 / xmlHashQLookup3
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// xmlHashScan3 / xmlHashScanFull3
// ═══════════════════════════════════════════════════════════════════════════════




// ═══════════════════════════════════════════════════════════════════════════════
// Dictionary Exports (xmlDict*)
// ═══════════════════════════════════════════════════════════════════════════════

/// Increment the reference counter of a dictionary.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlDictReference(xmlDict *dict);
/// ```
///
/// Returns 0 in case of success and -1 in case of error.
///
/// The count lives IN the shared dict memory (`Dict.ref_count`, upstream
/// `ref_counter`), so references made through one DSO are observed by every
/// other DSO (R-000177 — the pre-fix per-DSO side table partitioned the
/// count across the three-DSO facades).
#[no_mangle]
pub unsafe extern "C" fn xmlDictReference(dict: *mut c_void) -> c_int {
    if dict.is_null() {
        return -1;
    }
    let d = dict as *mut crate::libxml2::xml::dictionary::Dict;
    unsafe {
        (*d).ref_count
            .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    }
    0
}


/// Check if a string is owned by the dictionary.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlDictOwns(xmlDict *dict, const xmlChar *str);
/// ```
///
/// Returns 1 if `str` points into the dictionary's memory, 0 if not, and
/// -1 in case of error (NULL `dict` or `str`).
#[no_mangle]
pub unsafe extern "C" fn xmlDictOwns(dict: *mut c_void, str: *const xmlChar) -> c_int {
    if dict.is_null() || str.is_null() {
        return -1;
    }
    // The scan runs on the SHARED dict memory, so interned strings are
    // recognized across the three-DSO facades (R-000177).
    if unsafe {
        crate::libxml2::xml::dictionary::dict_owns(
            dict as *mut crate::libxml2::xml::dictionary::Dict,
            str,
        )
    } {
        1
    } else {
        0
    }
}

/// Internal dict-ownership predicate (no FFI/c_int): true when `s` is an
/// interned string owned by `dict`. Used by the tree teardown paths
/// (UPSTREAM-PARITY `DICT_FREE` in tree.c). Cross-DSO coherent — operates
/// on the shared dict memory.
pub(crate) fn dict_owns_str(dict: *mut c_void, s: *const xmlChar) -> bool {
    if dict.is_null() || s.is_null() {
        return false;
    }
    unsafe {
        crate::libxml2::xml::dictionary::dict_owns(
            dict as *mut crate::libxml2::xml::dictionary::Dict,
            s,
        )
    }
}

