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

/// Compare two NUL-terminated xmlChar strings for equality.
unsafe fn xml_chars_equal(a: *const xmlChar, b: *const xmlChar) -> bool {
    if a.is_null() || b.is_null() {
        return false;
    }
    libc::strcmp(a as *const libc::c_char, b as *const libc::c_char) == 0
}

/// IS_XSLT_REAL_NODE (xsltutils.h): document, element, text, cdata,
/// attribute, comment or PI node.
unsafe fn is_real_node(node: *mut _xmlNode) -> bool {
    if node.is_null() {
        return false;
    }
    let t = (*node).type_;
    t == XML_ELEMENT_NODE as c_int
        || t == XML_TEXT_NODE as c_int
        || t == XML_CDATA_SECTION_NODE as c_int
        || t == XML_ATTRIBUTE_NODE as c_int
        || t == XML_DOCUMENT_NODE as c_int
        || t == XML_HTML_DOCUMENT_NODE as c_int
        || t == XML_COMMENT_NODE as c_int
        || t == XML_PI_NODE as c_int
}

/// IS_BLANK_NODE: a text node whose content is only XML whitespace.
unsafe fn is_blank_node(node: *mut _xmlNode) -> bool {
    if node.is_null() || (*node).type_ != XML_TEXT_NODE as c_int {
        return false;
    }
    let content = (*node).content;
    if content.is_null() {
        return false;
    }
    let mut p = content;
    while *p != 0 {
        if !matches!(*p, b' ' | b'\t' | b'\n' | b'\r') {
            return false;
        }
        p = p.add(1);
    }
    true
}

/// Match a strip/preserve-space name test against an element name.
///
/// Upstream (imports.c `xsltFindElemSpaceHandling`) hashes on
/// `(node->name, node->ns->href)` and supports the `"*"` wildcard; the
/// candidate's compiler (`compile_space_rules`) stores only the raw name
/// token from the `elements` attribute, so matching is lexical: `"*"` or
/// exact string equality against the node's name.
unsafe fn space_name_matches(pattern: *const xmlChar, name: *const xmlChar) -> bool {
    if pattern.is_null() || name.is_null() {
        return false;
    }
    if *pattern == b'*' && *pattern.add(1) == 0 {
        return true;
    }
    libc::strcmp(pattern as *const libc::c_char, name as *const libc::c_char) == 0
}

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
#[no_mangle]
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

/// Process a single source node: find the matching template and apply it.
///
/// If no template matches, the engine's `apply_templates_to_node` applies
/// the built-in template rules (XSLT 1.0 §5.8), which is what upstream's
/// `xsltDefaultProcessOneNode` fallback does. Parameters are pushed onto
/// the variable stack for the duration of the template instantiation.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void
/// xsltProcessOneNode(xsltTransformContextPtr ctxt, xmlNodePtr contextNode,
///                    xsltStackElemPtr withParams);
/// ```
///
/// # SAFETY
///
/// - `ctxt` and `contextNode` must be valid pointers; `withParams` may be
///   NULL.
#[no_mangle]
pub unsafe extern "C" fn xsltProcessOneNode(
    ctxt: *mut _xsltTransformContext,
    contextNode: *mut _xmlNode,
    withParams: *mut _xsltStackElem,
) {
    if ctxt.is_null() || contextNode.is_null() {
        return;
    }
    // The template is looked up in `ctxt->mode`/`ctxt->modeURI`.
    crate::libxml2::xslt::transform::apply_templates_with_params(ctxt, contextNode, withParams);
}

/// Process a sequence constructor (`list`) on the current node, pushing
/// `params` onto the variable stack for the duration and popping them
/// afterwards without freeing them.
///
/// Wired to the engine's `execute_content` (the candidate's equivalent of
/// `xsltApplySequenceConstructor`). `templ` is unused — upstream marks it
/// `ATTRIBUTE_UNUSED` as well.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void
/// xsltApplyOneTemplate(xsltTransformContextPtr ctxt, xmlNodePtr contextNode,
///                      xmlNodePtr list, xsltTemplatePtr templ ATTRIBUTE_UNUSED,
///                      xsltStackElemPtr params);
/// ```
///
/// # SAFETY
///
/// - `ctxt` and `list` must be valid pointers; `params` may be NULL.
#[allow(clippy::while_immutable_condition)]
#[no_mangle]
pub unsafe extern "C" fn xsltApplyOneTemplate(
    ctxt: *mut _xsltTransformContext,
    contextNode: *mut _xmlNode,
    list: *mut _xmlNode,
    templ: *mut _xsltTemplate,
    params: *mut _xsltStackElem,
) {
    let _ = templ;
    if ctxt.is_null() || list.is_null() {
        return;
    }
    // CHECK_STOPPED
    if (*ctxt).state == crate::libxml2::xslt::transform::XSLT_STATE_STOPPED {
        return;
    }
    (*ctxt).node = contextNode;
    // Push the given xsl:param(s) onto the variable stack. Note that the
    // engine's xsltPushVariable rewrites each element's `next` link (it
    // chains onto the stack head), so the chain is walked by saving the
    // link before pushing.
    let old_vars_nr = (*ctxt).varsNr;
    let mut p = params;
    while !p.is_null() {
        let next = (*p).next;
        crate::libxml2::xslt::parameters::xsltPushParam(ctxt, p);
        p = next;
    }
    // Instantiate the sequence constructor.
    crate::libxml2::xslt::transform::execute_content(ctxt, list);
    // Pop the xsl:param(s) again but don't free them (upstream
    // xsltLocalVariablePop(ctxt, oldVarsNr, -2)).
    while (*ctxt).varsNr > old_vars_nr {
        crate::libxml2::xslt::parameters::xsltPopParam(ctxt);
    }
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
#[no_mangle]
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
#[no_mangle]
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

/// Apply the attribute sets named in `attrSets` (a whitespace-separated
/// list of QNames), or, when it is NULL, in the value of the attribute
/// node `inst`.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void
/// xsltApplyAttributeSet(xsltTransformContextPtr ctxt, xmlNodePtr node,
///                       xmlNodePtr inst, const xmlChar *attrSets);
/// ```
///
/// The port is `crate::libxml2::xslt::attributes`.
///
/// # SAFETY
///
/// - `ctxt` must be a valid pointer or NULL; `node`, `inst` and `attrSets`
///   may be NULL.
#[no_mangle]
pub unsafe extern "C" fn xsltApplyAttributeSet(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    inst: *mut _xmlNode,
    attrSets: *const xmlChar,
) {
    crate::libxml2::xslt::attributes::xslt_apply_attribute_set(ctxt, node, inst, attrSets);
}

/// Resolve the references between the attribute sets of a stylesheet and
/// its imports, moving every set into the stylesheet's table.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void
/// xsltResolveStylesheetAttributeSet(xsltStylesheetPtr style);
/// ```
///
/// # SAFETY
///
/// - `style` must be a valid `_xsltStylesheet`, or NULL.
#[no_mangle]
pub unsafe extern "C" fn xsltResolveStylesheetAttributeSet(style: *mut _xsltStylesheet) {
    crate::libxml2::xslt::attributes::xslt_resolve_stylesheet_attribute_set(style);
}

/// Free the memory used by a stylesheet's attribute sets.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void
/// xsltFreeAttributeSetsHashes(xsltStylesheetPtr style);
/// ```
///
/// # SAFETY
///
/// - `style` must be a valid `_xsltStylesheet`, or NULL.
#[no_mangle]
pub unsafe extern "C" fn xsltFreeAttributeSetsHashes(style: *mut _xsltStylesheet) {
    crate::libxml2::xslt::attributes::xslt_free_attribute_sets_hashes(style);
}

// ═══════════════════════════════════════════════════════════════════════════════
// Template lookup / cleanup (pattern.c, templates.c, imports.c)
// ═══════════════════════════════════════════════════════════════════════════════

/// Obsolete entry point (upstream templates.c): always returns NULL.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlNodePtr *
/// xsltTemplateProcess(xsltTransformContextPtr ctxt ATTRIBUTE_UNUSED,
///                     xmlNodePtr node) {
///     if (node == NULL)
///         return(NULL);
///     return(0);
/// }
/// ```
///
/// # SAFETY
///
/// - `node` may be any pointer; it is only null-checked.
#[no_mangle]
pub const unsafe extern "C" fn xsltTemplateProcess(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
) -> *mut *mut _xmlNode {
    let _ = ctxt;
    if node.is_null() {
        return ptr::null_mut();
    }
    ptr::null_mut()
}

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
#[no_mangle]
pub unsafe extern "C" fn xsltNextImport(cur: *mut _xsltStylesheet) -> *mut _xsltStylesheet {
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
#[no_mangle]
pub unsafe extern "C" fn xsltFindTemplate(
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

/// Clean up the state of the templates used by the stylesheet.
///
/// # UPSTREAM-PARITY
///
/// Upstream 1.1.45 (pattern.c) has an empty body:
///
/// ```c
/// void
/// xsltCleanupTemplates(xsltStylesheetPtr style ATTRIBUTE_UNUSED) {
/// }
/// ```
///
/// # SAFETY
///
/// - `style` may be any pointer; it is unused.
#[no_mangle]
pub const unsafe extern "C" fn xsltCleanupTemplates(style: *mut _xsltStylesheet) {
    let _ = style;
}

// ═══════════════════════════════════════════════════════════════════════════════
// Whitespace stripping (transform.c, imports.c)
// ═══════════════════════════════════════════════════════════════════════════════

/// Strip ignorable whitespace-only text nodes from the subtree rooted at
/// `node`, according to the stylesheet's strip/preserve-space rules.
///
/// Faithful port of the upstream node-level walk (transform.c 1.1.45),
/// including the per-style decision delegated to
/// [`xsltFindElemSpaceHandling`] (import precedence across the chain).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void
/// xsltApplyStripSpaces(xsltTransformContextPtr ctxt, xmlNodePtr node);
/// ```
///
/// # SAFETY
///
/// - `ctxt` and `node` must be valid pointers, or NULL (no-op).
#[no_mangle]
pub unsafe extern "C" fn xsltApplyStripSpaces(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
) {
    if ctxt.is_null() || node.is_null() {
        return;
    }
    let mut current = node;
    'walk: while !current.is_null() {
        // Cleanup blank children if this element's whitespace is to be
        // stripped.
        if is_real_node(current)
            && !(*current).children.is_null()
            && xsltFindElemSpaceHandling(ctxt, current) != 0
        {
            let mut cur = (*current).children;
            while !cur.is_null() {
                let next = (*cur).next;
                if is_blank_node(cur) {
                    crate::libxml2::xml::tree::unlink_node(cur);
                    crate::libxml2::xml::tree::free_node(cur);
                }
                cur = next;
            }
        }
        // Skip to the next node in document order.
        if (*node).type_ == XML_ENTITY_REF_NODE as c_int {
            // Process deep inside entities (upstream recurses on the root
            // argument's children).
            xsltApplyStripSpaces(ctxt, (*node).children);
        }
        if !(*current).children.is_null() && (*current).type_ != XML_ENTITY_REF_NODE as c_int {
            current = (*current).children;
        } else if !(*current).next.is_null() {
            current = (*current).next;
        } else {
            loop {
                current = (*current).parent;
                if current.is_null() {
                    break;
                }
                if current == node {
                    break 'walk;
                }
                if !(*current).next.is_null() {
                    current = (*current).next;
                    break;
                }
            }
        }
    }
}

/// Check whether the stylesheet (or any of its imports) has strip-space
/// rules requiring whitespace handling.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int
/// xsltNeedElemSpaceHandling(xsltTransformContextPtr ctxt) {
///     xsltStylesheetPtr style;
///     if (ctxt == NULL)
///         return(0);
///     style = ctxt->style;
///     while (style != NULL) {
///         if (style->stripSpaces != NULL)
///             return(1);
///         style = xsltNextImport(style);
///     }
///     return(0);
/// }
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be a valid pointer, or NULL (returns 0).
#[no_mangle]
pub unsafe extern "C" fn xsltNeedElemSpaceHandling(ctxt: *mut _xsltTransformContext) -> c_int {
    if ctxt.is_null() {
        return 0;
    }
    let mut style = (*ctxt).style;
    while !style.is_null() {
        if !(*style).stripSpaces.is_null() {
            return 1;
        }
        style = xsltNextImport(style);
    }
    0
}

/// Find strip-space or preserve-space information for an element, walking
/// the import chain in import-precedence order.
///
/// Returns 1 if whitespace-only children should be stripped, 0 if
/// preserved. Within a stylesheet the decision mirrors the engine's
/// `xsltShouldStripSpace`: the deepest-matching strip rule wins over a
/// same-depth preserve rule, and preserve wins ties (the candidate stores
/// strip and preserve rules in separate lists; upstream stores both values
/// in one hash where the last declaration wins — see the note in
/// `src/xslt/whitespace/mod.rs`).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int
/// xsltFindElemSpaceHandling(xsltTransformContextPtr ctxt, xmlNodePtr node);
/// ```
///
/// # SAFETY
///
/// - `ctxt` and `node` must be valid pointers, or NULL (returns 0).
#[no_mangle]
pub unsafe extern "C" fn xsltFindElemSpaceHandling(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
) -> c_int {
    if ctxt.is_null() || node.is_null() {
        return 0;
    }
    let name = (*node).name;
    let mut style = (*ctxt).style;
    while !style.is_null() {
        // Best matching strip rule for this name (by import depth).
        let mut strip_depth = -1;
        let mut e = (*style).stripSpaces as *mut crate::libxml2::xslt::whitespace::_xsltStripSpace;
        while !e.is_null() {
            if space_name_matches((*e).name, name) && (*e).depth > strip_depth {
                strip_depth = (*e).depth;
            }
            e = (*e).next;
        }
        // Best matching preserve rule (preserve-list head carried in the
        // unused nsDefs slot, candidate-internal).
        let mut preserve_depth = -1;
        let mut e = (*style).nsDefs as *mut crate::libxml2::xslt::whitespace::_xsltStripSpace;
        while !e.is_null() {
            if space_name_matches((*e).name, name) && (*e).depth > preserve_depth {
                preserve_depth = (*e).depth;
            }
            e = (*e).next;
        }
        if strip_depth >= 0 || preserve_depth >= 0 {
            if strip_depth > preserve_depth {
                return 1;
            }
            return 0;
        }
        // Upstream fallbacks (never set by the candidate's compiler):
        // stripAll == 1 strips everything, -1 preserves everything.
        if (*style).stripAll == 1 {
            return 1;
        }
        if (*style).stripAll == -1 {
            return 0;
        }
        style = xsltNextImport(style);
    }
    0
}
