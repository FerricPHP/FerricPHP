// Derived from libxslt 1.1.45 namespaces.c, through libxml-rs 0.1.0-alpha.60 src/xslt/namespace_alias/mod.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT namespace aliasing (§33, §85 Phase 8).
//!
//! `<xsl:namespace-alias>` maps a namespace URI in the stylesheet to a
//! different namespace URI in the result. This allows stylesheets to
//! generate elements in the XSLT namespace itself (e.g., generating
//! stylesheets as output).
//!
//! # UPSTREAM-PARITY
//!
//! Upstream libxslt (namespaces.c) stores namespace aliases in a hash on
//! the stylesheet (`nsAliases`), keyed by the stylesheet-side namespace
//! URI. When copying namespace declarations to the result tree, the alias
//! mapping is applied: a namespace declared with the stylesheet URI is
//! emitted with the result URI instead.
//!
//! # Upstream contract
//!
//! Parity target: upstream libxslt `namespaces.c` + `preproc.c` (1.1.45;
//! `SRC-LIBXSLT-1.1.42-NAMESPACES-C` under oracle/historical/src).
//! Subsystem census: xslt-compilation, xslt-namespace-alias. Behavior is
//! governed by XSLT 1.0 namespace-alias semantics (W3C-XSLT-1.0).
//!
//! # Conceptual behavior
//!
//! Compilation records each `xsl:namespace-alias stylesheet-prefix=
//! result-prefix` pair: the stylesheet-side URI is the key and the
//! result-side URI the value. When result elements/attributes are emitted,
//! any namespace declaration whose URI matches a stylesheet-side key is
//! emitted under the mapped result URI, so literal XSLT-namespace output
//! becomes a plain result-namespace element.
//!
//! # Ownership & safety invariants
//!
//! Each `_xsltNsAlias` is heap-allocated, owns duplicated
//! `resultNs`/`styleNs` strings, and is owned by the stylesheet `nsAliases`
//! chain (freed by `xsltFreeNsAlias` from `xsltFreeStylesheet`). On
//! allocation failure the partial entry and its copied strings are freed
//! exactly once. Aliases are duplicated from the stylesheet document so
//! they outlive the document (documents may be freed independently).
//!
//! # Historical quirks & epochs
//!
//! Namespace aliasing has been part of libxslt since the 1.1 series
//! (2004+; atlas/HISTORY.md) and sits inside the E-008 frozen epoch
//! (2009 → 1.1.45; atlas/SEMANTIC_EPOCHS.md): the alias application is
//! byte-identical across all oracle versions. The candidate keeps the
//! upstream hash-key semantics (stylesheet-side URI) in a linked list
//! storage.
//!
//! # Deliberate oddities
//!
//! - Upstream stores aliases in an `xmlHashTable`; the candidate uses a
//!   linked list in the same `nsAliases` slot (linear lookup), a
//!   documented storage divergence with identical observable semantics.
//! - Result-URI and stylesheet-URI are both duplicated, even though the
//!   stylesheet-side URI usually lives in the stylesheet document — a
//!   defensive choice that keeps alias lifetime independent of the doc.
//!
//! # Proving courts
//!
//! CLI-XSLTPROC (stylesheets that emit stylesheets via namespace-alias),
//! XSLT-001, and the in-crate `cargo test` suites.
//!
//! # Tempting simplifications that would break parity
//!
//! - Dropping the result-side mapping (emitting the stylesheet URI
//!   verbatim) breaks literal-result-element output in the XSLT
//!   namespace — the exact use case namespace-alias exists for.
//! - Borrowing the URI strings instead of duplicating them breaks when
//!   the stylesheet document is freed before the aliases are consumed.
//! - Freeing the borrowed `inst`-style pointers would double-free
//!   stylesheet-document nodes (R-000103 lesson).

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::structs::*;
use std::ptr;


/// Free a namespace alias.
///
/// # SAFETY
///
/// - `alias` must be a valid `_xsltNsAlias` allocated by this library.
pub unsafe fn xsltFreeNsAlias(alias: *mut _xsltNsAlias) {
    if alias.is_null() {
        return;
    }
    if !(*alias).resultNs.is_null() {
        libc::free((*alias).resultNs as *mut libc::c_void);
    }
    if !(*alias).styleNs.is_null() {
        libc::free((*alias).styleNs as *mut libc::c_void);
    }
    (*alias).next = ptr::null_mut();
    xmlFreeImpl(alias as *mut libc::c_void);
}

/// Free all namespace aliases in a stylesheet.
///
/// # SAFETY
///
/// - `style` must be a valid `_xsltStylesheet`.
pub unsafe fn xsltFreeNsAliases(style: *mut _xsltStylesheet) {
    if style.is_null() {
        return;
    }
    let mut cur = (*style).nsAliases as *mut _xsltNsAlias;
    (*style).nsAliases = ptr::null_mut();
    while !cur.is_null() {
        let next = (*cur).next;
        xsltFreeNsAlias(cur);
        cur = next;
    }
}



