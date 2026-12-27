// Derived from libxslt 1.1.45 transform.c, pattern.c, imports.c, attributes.c and templates.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_xslt_apply.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! C ABI exports for libxslt.so.1 — the "apply" family (§16, Phase 8).
//!
//! This module implements the template-application and pattern-matching
//! entry points of the libxslt 1.1.45 C ABI:
//!
//! - Template application: `xsltApplyTemplates`, `xsltProcessOneNode`,
//!   `xsltApplyOneTemplate`, `xsltApplyImports`, `xsltCallTemplate`
//! - Attribute sets: `xsltApplyAttributeSet`,
//!   `xsltResolveStylesheetAttributeSet`, `xsltFreeAttributeSetsHashes`
//! - Template lookup/cleanup: `xsltTemplateProcess`, `xsltNextImport`,
//!   `xsltCleanupTemplates` (`xsltGetTemplate`, `xsltFreeTemplateHashes`
//!   and the `xsltCompMatch` API are pattern.c's, in `xslt/patterns`)
//! - Whitespace stripping: `xsltApplyStripSpaces`,
//!   `xsltNeedElemSpaceHandling`, `xsltFindElemSpaceHandling`
//!
//! Where the native-Rust XSLT engine in `src/xslt/*` already implements the
//! upstream behaviour (the engine is oracle-tested through the xsltproc
//! CLI), the exports below are wired to it; the rest are faithful ports of
//! the upstream C sources in `archaeology/libxslt-git/libxslt/`.
//!
//! # Upstream contract
//!
//! Parity target is upstream `transform.c` (libxslt 1.1.45,
//! SRC-LIBXSLT-1.1.45-TRANSFORM-C) with the `transform.h`/`templates.h`
//! signatures; R-000166 (11.1-P) exercised this family in the XSLT
//! number/apply probes.
//!
//! # Conceptual behavior
//!
//! This module implements the template-application ABI: `xsltApplyTemplates`
//! and the process/apply entry points, attribute-set application, template
//! lookup and cleanup and whitespace stripping. Engine-backed where the native-Rust engine already
//! implements the behavior; faithful ports otherwise.
//!
//! # Ownership & safety invariants
//!
//! Compiled patterns (`xsltCompMatchPtr`) are caller-owned (freed with
//! `xsltFreeCompMatchList`); template application never takes ownership of the
//! source doc (caller keeps it, result doc is caller-owned per OWNERSHIP_ATLAS
//! section 4); `xsltApplyAttributeSet` runs against the callers result tree
//! in place.
//!
//! # Historical quirks & epochs
//!
//! E-008: XSLT transform output has been byte-identical since 1.1.26 (2009) —
//! this family targets that frozen epoch. R-000166 fixed `format-number`/
//! `value-of` number formatting (CLI-XSLTPROC-0014/0015/0017) in the exec
//! family that shares the apply machinery.
//!
//! # Deliberate oddities
//!
//! `xsltApplyImports`/`xsltNextImport` follow upstreams import-chain
//! semantics including the style-sheet list order; the whitespace stripping
//! helpers reproduce upstreams `xmlKeepBlanksDefaultValue` dependence.
//!
//! # Proving courts
//!
//! The CLI-XSLTPROC court cases (basic/num/empty, E-008 stable) plus the XSLT
//! court family and DSO-LOADER/HEADER-COMPILE cover this module; the
//! apply/pattern unit tests run under cargo test.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to evaluate templates directly against the
//! source document without the compiled-pattern cache — the `xsltCompMatch`
//! API is public and the CLI-XSLTPROC matching courts depend on the match
//! semantics; removing the API surface would break linking. Another shortcut,
//! taking ownership of the source doc in `xsltApplyTemplates`, would break the
//! caller-owned source contract.

#![allow(non_snake_case)]
#![allow(unused_variables)]

use core::ptr;
use std::os::raw::{c_int, c_void};

use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::abi::types::*;

// ═══════════════════════════════════════════════════════════════════════════════
// Helpers
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// Template application (transform.c)
// ═══════════════════════════════════════════════════════════════════════════════

/// Process an `xsl:apply-templates` instruction on the current node.
///
/// Wired to the engine's `process_apply_templates`, which re-derives the
/// `select`/`mode` attributes and `xsl:with-param`/`xsl:sort` children from
/// the instruction node at run time (the candidate does not populate
/// `xsltElemPreComp` structs, so `castedComp` is ignored; upstream uses it
/// only to retrieve the precompiled `select`/`mode`/`with-param` data).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void
/// xsltApplyTemplates(xsltTransformContextPtr ctxt, xmlNodePtr node,
///                    xmlNodePtr inst, xsltElemPreCompPtr castedComp);
/// ```
///
/// # SAFETY
///
/// - `ctxt`, `node` and `inst` must be valid pointers.
pub unsafe extern "C" fn xsltApplyTemplates(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    inst: *mut _xmlNode,
    castedComp: *mut c_void,
) {
    let _ = castedComp;
    if ctxt.is_null() || node.is_null() || inst.is_null() {
        return;
    }
    // The engine evaluates `select`/`mode`/`with-param` relative to the
    // context node stored in `ctxt->node` (upstream sets the current node
    // before processing each selected source node).
    (*ctxt).node = node;
    crate::libxml2::xslt::transform::process_apply_templates(ctxt, inst);
}



/// Process an `xsl:apply-imports` instruction.
///
/// Wired to the engine's `process_apply_imports`, which applies the
/// template xsltGetTemplate finds for the current node in the stylesheets
/// the current template rule's stylesheet imports. The engine reads the
/// current node and rule from `ctxt->node` and `ctxt->currentTemplateRule`,
/// so the context node is set first. `comp` is ignored (no precompiled instruction data in the
/// candidate).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void
/// xsltApplyImports(xsltTransformContextPtr ctxt, xmlNodePtr contextNode,
///                  xmlNodePtr inst, xsltElemPreCompPtr comp ATTRIBUTE_UNUSED);
/// ```
///
/// # SAFETY
///
/// - `ctxt` and `inst` must be valid pointers.
pub unsafe extern "C" fn xsltApplyImports(
    ctxt: *mut _xsltTransformContext,
    contextNode: *mut _xmlNode,
    inst: *mut _xmlNode,
    comp: *mut c_void,
) {
    let _ = comp;
    if ctxt.is_null() || inst.is_null() {
        return;
    }
    (*ctxt).node = contextNode;
    crate::libxml2::xslt::transform::process_apply_imports(ctxt, inst);
}

/// Process an `xsl:call-template` instruction.
///
/// Wired to the engine's `process_call_template` (which resolves the named
/// template, collects and pushes `xsl:with-param` values, and instantiates
/// the template body). `castedComp` is ignored — the engine looks the
/// template up by the `name` attribute at run time.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void
/// xsltCallTemplate(xsltTransformContextPtr ctxt, xmlNodePtr node,
///                  xmlNodePtr inst, xsltElemPreCompPtr castedComp);
/// ```
///
/// # SAFETY
///
/// - `ctxt`, `node` and `inst` must be valid pointers.
pub unsafe extern "C" fn xsltCallTemplate(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    inst: *mut _xmlNode,
    castedComp: *mut c_void,
) {
    let _ = castedComp;
    if ctxt.is_null() || node.is_null() || inst.is_null() {
        return;
    }
    // Upstream: a call-template is only meaningful while a result tree is
    // being constructed.
    if (*ctxt).insert.is_null() {
        return;
    }
    (*ctxt).node = node;
    crate::libxml2::xslt::transform::process_call_template(ctxt, inst);
}

// ═══════════════════════════════════════════════════════════════════════════════
// Attribute sets (attributes.c)
// ═══════════════════════════════════════════════════════════════════════════════




// ═══════════════════════════════════════════════════════════════════════════════
// Template lookup / cleanup (pattern.c, templates.c, imports.c)
// ═══════════════════════════════════════════════════════════════════════════════


/// Find the next stylesheet in import precedence.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xsltStylesheetPtr
/// xsltNextImport(xsltStylesheetPtr cur) {
///     if (cur == NULL)
///         return(NULL);
///     if (cur->imports != NULL)
///         return(cur->imports);
///     if (cur->next != NULL)
///         return(cur->next) ;
///     do {
///         cur = cur->parent;
///         if (cur == NULL) break;
///         if (cur->next != NULL) return(cur->next);
///     } while (cur != NULL);
///     return(cur);
/// }
/// ```
///
/// # SAFETY
///
/// - `cur` must be a valid `_xsltStylesheet` pointer, or NULL.
pub unsafe fn xsltNextImport(cur: *mut _xsltStylesheet) -> *mut _xsltStylesheet {
    if cur.is_null() {
        return ptr::null_mut();
    }
    if !(*cur).imports.is_null() {
        return (*cur).imports;
    }
    if !(*cur).next.is_null() {
        return (*cur).next;
    }
    let mut c = cur;
    loop {
        c = (*c).parent;
        if c.is_null() {
            break;
        }
        if !(*c).next.is_null() {
            return (*c).next;
        }
    }
    ptr::null_mut()
}

/// The template named `{nameURI}name` in import precedence (imports.c
/// xsltFindTemplate): each stylesheet's `namedTemplates`, from the
/// context's own along xsltNextImport.
///
/// # SAFETY
///
/// - `ctxt` must be a valid transform context, or NULL.
/// - `name` and `nameURI` must be NUL-terminated strings, or NULL.
pub unsafe fn xsltFindTemplate(
    ctxt: *mut _xsltTransformContext,
    name: *const xmlChar,
    nameURI: *const xmlChar,
) -> *mut _xsltTemplate {
    if ctxt.is_null() || name.is_null() {
        return ptr::null_mut();
    }
    let mut style = (*ctxt).style;
    while !style.is_null() {
        if !(*style).namedTemplates.is_null() {
            let cur = crate::libxml2::abi::exports_xml2::xmlHashLookup2(
                (*style).namedTemplates,
                name,
                nameURI,
            );
            if !cur.is_null() {
                return cur.cast();
            }
        }
        style = xsltNextImport(style);
    }
    ptr::null_mut()
}


// ═══════════════════════════════════════════════════════════════════════════════
// Whitespace stripping (transform.c, imports.c)
// ═══════════════════════════════════════════════════════════════════════════════



