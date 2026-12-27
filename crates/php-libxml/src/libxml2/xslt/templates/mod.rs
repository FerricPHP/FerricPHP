// Derived from libxslt 1.1.45 xslt.c (xsltFreeTemplate, xsltFreeTemplates), through libxml-rs 0.1.0-alpha.60 src/xslt/templates/mod.rs. Similarity metric to original: 10%
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT templates: their teardown (xsltFreeTemplate, xsltFreeTemplates).
//! Named templates are found through each stylesheet's `namedTemplates`
//! (imports.c xsltFindTemplate, in abi/exports_xslt_apply.rs).
//!
//! Matching templates to nodes is pattern.c's: the compiled patterns live
//! in the stylesheet's template tables (`xslt/patterns`, `xsltAddTemplate`
//! and `xsltGetTemplate`), which own them, so a template frees only its
//! strings and its in-scope namespace list. Its content belongs to the
//! stylesheet document.

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::structs::*;
use std::os::raw::c_void;
use std::ptr;

// ── Template destruction ─────────────────────────────────────────────────

/// Free a single template and its owned resources.
///
/// Releases the inherited namespace array, match pattern, and content
/// tree, then frees the template struct itself.
///
/// Safe to call with a null pointer (no-op).
///
/// # Safety
///
/// After this call the pointer must not be dereferenced.
/// Calling `xsltFreeTemplate` twice on the same pointer is undefined
/// behaviour.
#[no_mangle]
pub unsafe extern "C" fn xsltFreeTemplate(templ: *mut _xsltTemplate) {
    if templ.is_null() {
        return;
    }

    // The profiler's call graph (xslt.c xsltFreeTemplate).
    if !(*templ).templCalledTab.is_null() {
        libc::free((*templ).templCalledTab.cast::<libc::c_void>());
        (*templ).templCalledTab = ptr::null_mut();
    }
    if !(*templ).templCountTab.is_null() {
        libc::free((*templ).templCountTab.cast::<libc::c_void>());
        (*templ).templCountTab = ptr::null_mut();
    }

    // Free inherited namespace declarations.
    // The inheritedNs array contains `inheritedNsNr` pointers to xmlNs
    // structs. We free the array itself but not the individual namespace
    // declarations (they are owned by the document or stylesheet).
    if !(*templ).inheritedNs.is_null() {
        xmlFreeImpl((*templ).inheritedNs as *mut c_void);
        (*templ).inheritedNs = ptr::null_mut();
        (*templ).inheritedNsNr = 0;
    }

    // The compiled match pattern belongs to the stylesheet's template
    // tables (pattern.c xsltFreeTemplateHashes).
    // Free the match string (compiler copy).
    if !(*templ).r#match.is_null() {
        libc::free((*templ).r#match as *mut libc::c_void);
        (*templ).r#match = ptr::null_mut();
    }
    // Free the name/mode strings (heap copies made by the compiler via
    // xmlGetProp). These are NOT borrowed from the stylesheet document.
    if !(*templ).name.is_null() {
        libc::free((*templ).name as *mut libc::c_void);
        (*templ).name = ptr::null_mut();
    }
    if !(*templ).nameURI.is_null() {
        libc::free((*templ).nameURI as *mut libc::c_void);
        (*templ).nameURI = ptr::null_mut();
    }
    if !(*templ).mode.is_null() {
        libc::free((*templ).mode as *mut libc::c_void);
        (*templ).mode = ptr::null_mut();
    }
    if !(*templ).modeURI.is_null() {
        libc::free((*templ).modeURI as *mut libc::c_void);
        (*templ).modeURI = ptr::null_mut();
    }

    // The template content (instruction tree) is NOT freed here: it is
    // owned by the stylesheet document (style->doc) and is released when
    // xsltFreeStylesheet frees the document. Freeing it here would
    // double-free the nodes. This matches upstream libxslt, where
    // xsltFreeTemplate does not release the content tree.

    // Clear pointers so any use-after-free is more likely to crash
    // deterministically rather than silently corrupting.
    (*templ).next = ptr::null_mut();
    (*templ).style = ptr::null_mut();

    // Free the template struct itself.
    xmlFreeImpl(templ as *mut c_void);
}

/// Free all templates in a stylesheet's template list.
///
/// Walks the `templates` linked list and frees each template. Also
/// frees any templates on the `templatesFree` free list (recycling
/// cache).
///
/// Safe to call with a null pointer (no-op).
///
/// # Safety
///
/// After this call the stylesheet's template pointers are invalidated.
#[no_mangle]
pub unsafe extern "C" fn xsltFreeTemplates(style: *mut _xsltStylesheet) {
    if style.is_null() {
        return;
    }

    // Free the active template list.
    let mut templ: *mut _xsltTemplate = (*style).templates;
    while !templ.is_null() {
        let next: *mut _xsltTemplate = (*templ).next;
        xsltFreeTemplate(templ);
        templ = next;
    }
    (*style).templates = ptr::null_mut();
}
