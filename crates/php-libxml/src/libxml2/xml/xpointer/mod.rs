// Derived from libxml2 2.15.3 xpointer.c through libxml-rs 0.1.0-alpha.60 src/xml/xpointer/mod.rs, and from libxml2 2.9.14 xpointer.c (the shorthand ID lookup and the XInclude evaluation).
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XPointer implementation (§26, §85 Phase 5).
//!
//! XML Pointer Language (XPointer) v1.0 support based on the
//! [XPointer Framework](https://www.w3.org/TR/xptr-framework/) and
//! [element() Scheme](https://www.w3.org/TR/xptr-element/) W3C Recommendations.
//!
//! This module provides:
//!
//! - **Shorthand pointers** — bare names treated as element IDs
//! - **`element()` scheme** — `element(id)` or `element(id/N/M/…)` for
//!   child-axis traversal
//! - **`xmlXPtrEval` C ABI** — for interop with libxml2 consumers
//!
//! The caller is responsible for stripping the `#` from the URI fragment;
//! this module receives only the fragment content.
//!
//! # Upstream contract
//!
//! Mirrors upstream `xpointer.c` / `xpointer.h`
//! (`SRC-LIBXML2-2.15.0-XPOINTER-C`, parity target libxml2 2.15.3 oracle)
//! implementing the W3C-XPTR-1.0 framework: shorthand pointers, the
//! `element()` scheme (with child-axis positions `id/N/M`), and the
//! `xmlXPtrEval` / `xmlXPtrEvalNodeSet` C ABI entry points that XInclude
//! uses for `xpointer` attributes.
//!
//! # Conceptual behavior
//!
//! Evaluates an XPointer fragment against a document: a scheme-based
//! pointer (`scheme(data)`) is parsed and dispatched, and a bare name
//! falls back to shorthand semantics (element with that ID). The
//! `element(id/N/M)` form walks the child axis 1-indexed, per the XPointer
//! element() scheme. The XPath/XPointer context adapter converts between
//! this module and the xpath engine.
//!
//! # Ownership & safety invariants
//!
//! `doc` is borrowed for the evaluation; results are borrowed node
//! pointers into that document (never freed here). The caller owns the
//! document and the fragment string. The context adapter allocates
//! XPath objects that are freed before returning.
//!
//! # Historical quirks & epochs
//!
//! XPointer had a burst of CVE-2016-* fixes in the 2016 epoch
//! (SEC-0009: commits 9ab01a27, c1d1f712, 2016-06-28) that hardened the
//! element()/child-axis path this module mirrors; behavior targets the
//! 2.15.3 oracle.
//!
//! # Deliberate oddities
//!
//! The `#`-stripping contract is deliberate: upstream callers pass the
//! raw fragment after `#`, and xmlXPtrEval operates on the fragment
//! content — the candidate keeps the split explicit at the boundary.
//!
//! # Proving courts
//!
//! The XPOINTER court family (incl. XInclude xpointer cases) compares
//! resolution byte-identical against the oracle; XINCLUDE differential
//! probes exercise xmlXPtrEvalNodeSet end-to-end.
//!
//! # Tempting simplifications that would break parity
//!
//! Do not restrict xptr_eval to shorthand IDs only: the element() scheme
//! with child positions is part of the XPointer framework and XInclude
//! depends on it. Do not strip the `#` inside the module — callers that
//! pass a full fragment would silently break.

use crate::libxml2::abi::structs::{_xmlDoc, _xmlNode};
use crate::libxml2::abi::types::xmlElementType::{XML_ATTRIBUTE_NODE, XML_ELEMENT_NODE};
use crate::libxml2::xml::xpath::types::NodeSet;
use std::ffi::CStr;

use std::os::raw::c_char;
use std::ptr;

// ═══════════════════════════════════════════════════════════════════════════════
// Public API
// ═══════════════════════════════════════════════════════════════════════════════

/// Evaluate an XPointer expression and return the pointed-to node.
///
/// Supports:
/// - **Shorthand pointers** — bare name treated as an element ID.
/// - **`element()` scheme** — `element(id)` selects the element with that ID;
///   `element(id/N)` selects the N-th child (1-indexed) of that element, etc.
///
/// Returns `None` if the pointer does not resolve to a node.
///
/// # Parameters
///
/// * `expr` — the XPointer expression (without the leading `#`).
/// * `doc` — pointer to the XML document to search in.
///
/// # Safety
///
/// `doc` must be a valid, non-null pointer to a fully parsed `_xmlDoc`.
pub unsafe fn xptr_eval(expr: &str, doc: *mut _xmlDoc) -> Option<*mut _xmlNode> {
    if doc.is_null() {
        return None;
    }

    let expr = expr.trim();

    if expr.is_empty() {
        return None;
    }

    // Try to parse as a scheme-based pointer: scheme(data)
    if let Some(result) = try_eval_scheme(expr, doc) {
        return result;
    }

    // Fall back to shorthand pointer (bare name as ID).
    shorthand_lookup(expr, doc)
}


/// What libxml2 2.9.14's `xmlXPtrEval` hands XInclude for an XPointer.
pub(crate) enum XPtrOutcome {
    /// The evaluation failed (upstream returns NULL).
    Failed,
    /// The selected nodes, in document order.
    NodeSet(Vec<*mut _xmlNode>),
}

/// libxml2 2.9.14 xmlerror.h `XML_XPTR_UNKNOWN_SCHEME`.
const XML_XPTR_UNKNOWN_SCHEME: std::os::raw::c_int = 1900;

/// Report an XPath compile failure as upstream's `xmlXPathErr` does: the
/// error-table message for its code, "Invalid expression" for most.
///
/// # Safety
///
/// `doc` must be a valid document.
unsafe fn raise_xpath_compile_error(doc: *mut _xmlDoc, code: std::os::raw::c_int, expr: &str) {
    use crate::libxml2::abi::types::{
        XPATH_EXPR_ERROR, XPATH_INVALID_PREDICATE_ERROR, XPATH_RECURSION_LIMIT_EXCEEDED,
    };
    let (code, msg) = if code == XPATH_INVALID_PREDICATE_ERROR {
        (code, "Invalid predicate")
    } else if code == XPATH_RECURSION_LIMIT_EXCEEDED {
        (code, "Recursion limit exceeded")
    } else {
        (XPATH_EXPR_ERROR, "Invalid expression")
    };
    unsafe {
        let ctxt = crate::libxml2::abi::exports_xml2::xmlXPathNewContext(doc);
        if ctxt.is_null() {
            return;
        }
        crate::libxml2::abi::exports_xml2::raise_xpath_error(ctxt, code, msg, expr);
        crate::libxml2::abi::exports_xml2::xmlXPathFreeContext(ctxt);
    }
}

/// Evaluate an XPointer for XInclude (xinclude.c `xmlXIncludeLoadDoc`): an
/// `xpointer(...)` scheme yields its XPath node-set, `element(...)` and a
/// shorthand pointer the node they name, if any; an unknown scheme, or an
/// expression that does not give a node-set, fails.
///
/// # Safety
///
/// `doc` must be NULL or a valid pointer to a fully parsed `_xmlDoc`.
pub(crate) unsafe fn xptr_eval_for_xinclude(expr: &[u8], doc: *mut _xmlDoc) -> XPtrOutcome {
    let Ok(expr) = std::str::from_utf8(expr) else {
        return XPtrOutcome::Failed;
    };
    if doc.is_null() {
        return XPtrOutcome::Failed;
    }
    let inner = strip_scheme(expr, "xpointer").or_else(|| strip_scheme(expr, "xpointer1"));
    if let Some(inner) = inner {
        let compiled = match crate::libxml2::xml::xpath::compile_result(inner) {
            Ok(compiled) => compiled,
            Err(e) => {
                unsafe { raise_xpath_compile_error(doc, e.error_code, inner) };
                return XPtrOutcome::Failed;
            }
        };
        let mut ctx = crate::libxml2::xml::xpath::context::XPathContext::new(doc);
        ctx.set_context_node(doc as *mut crate::libxml2::abi::structs::_xmlNode);
        return match crate::libxml2::xml::xpath::evaluate(&compiled, &mut ctx) {
            Some(mut value) => {
                crate::libxml2::xml::xpath::sort_result(&mut value);
                match value {
                    crate::libxml2::xml::xpath::types::XPathValue::NodeSet(ns) => {
                        XPtrOutcome::NodeSet(ns.iter().collect())
                    }
                    _ => XPtrOutcome::Failed,
                }
            }
            None => XPtrOutcome::Failed,
        };
    }
    if let Some(inner) = strip_scheme(expr, "element") {
        return XPtrOutcome::NodeSet(
            unsafe { eval_element_scheme(inner, doc) }
                .into_iter()
                .collect(),
        );
    }
    if let Some(open) = expr.find('(') {
        // xmlXPtrEvalXPtrPart: "unsupported scheme '%s'".
        let name = &expr[..open];
        let msg = format!("unsupported scheme '{name}'\n");
        let name_c = std::ffi::CString::new(name).unwrap_or_default();
        unsafe {
            crate::libxml2::xml::errors::raise_ctxt_error(
                None,
                ptr::null_mut(),
                None,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                crate::libxml2::abi::types::XML_FROM_XPOINTER,
                XML_XPTR_UNKNOWN_SCHEME,
                crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_ERROR as std::os::raw::c_int,
                ptr::null(),
                0,
                name_c.as_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                0,
                msg.as_bytes(),
            );
        }
        return XPtrOutcome::Failed;
    }
    XPtrOutcome::NodeSet(unsafe { shorthand_lookup(expr, doc) }.into_iter().collect())
}


// ═══════════════════════════════════════════════════════════════════════════════
// C ABI
// ═══════════════════════════════════════════════════════════════════════════════


/// Evaluate an XPointer expression and return a node-set.
///
/// Corresponds to `xmlXPtrEval` returning a node-set in some libxml2 APIs.
///
/// # Safety
///
/// * `expr` must be a valid null-terminated C string.
/// * `doc` must be a valid pointer to `_xmlDoc` or NULL.
pub unsafe fn xmlXPtrEvalNodeSet(
    expr: *const c_char,
    doc: *mut _xmlDoc,
) -> *mut crate::libxml2::abi::structs::_xmlNodeSet {
    if expr.is_null() || doc.is_null() {
        return ptr::null_mut();
    }

    let expr_str = match unsafe { CStr::from_ptr(expr) }.to_str() {
        Ok(s) => s,
        Err(_) => return ptr::null_mut(),
    };

    let node = unsafe { xptr_eval(expr_str, doc) };

    let mut ns = NodeSet::new();
    if let Some(n) = node {
        ns.push(n);
    }

    unsafe { ns.to_raw() }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Scheme-based pointer evaluation
// ═══════════════════════════════════════════════════════════════════════════════

/// Try to evaluate `expr` as a scheme-based pointer (`scheme(data)`).
///
/// Returns `None` if the expression does not match a known scheme pattern.
///
/// # Safety
///
/// - `doc` must be NULL or a valid pointer to a live `_xmlDoc` whose node tree
///   stays alive for the duration of the call; it is forwarded to
///   `eval_element_scheme`, which walks the tree through raw node pointers.
unsafe fn try_eval_scheme(expr: &str, doc: *mut _xmlDoc) -> Option<Option<*mut _xmlNode>> {
    let expr = expr.trim();

    // Try to match `element(...)` scheme
    if let Some(inner) = strip_scheme(expr, "element") {
        return Some(unsafe { eval_element_scheme(inner, doc) });
    }

    // `xpointer(...)` scheme: the inner text is an XPath expression
    // evaluated against the document (bug43364 uses
    // `xpointer="xpointer(/root/a)"` includes).
    if let Some(inner) = strip_scheme(expr, "xpointer") {
        return Some(unsafe { eval_xpointer_scheme(inner, doc) });
    }

    // No known scheme matched; return None to let the caller fall back to
    // shorthand pointer.
    None
}

/// Evaluate an `xpointer(...)` scheme: run the inner XPath expression against
/// the document and return the first selected node.
///
/// # Safety
///
/// - `doc` must be NULL or a valid `_xmlDoc`; the returned node is owned by
///   the document (borrowed).
unsafe fn eval_xpointer_scheme(inner: &str, doc: *mut _xmlDoc) -> Option<*mut _xmlNode> {
    let mut ctx = crate::libxml2::xml::xpath::context::XPathContext::new(doc);
    ctx.set_context_node(doc as *mut crate::libxml2::abi::structs::_xmlNode);
    match crate::libxml2::xml::xpath::evaluate_str(inner, &mut ctx) {
        Some(crate::libxml2::xml::xpath::types::XPathValue::NodeSet(ns)) => ns.first(),
        _ => None,
    }
}

/// Strip a scheme name and parentheses from the front of `expr`.
///
/// If `expr` starts with `scheme(` and ends with `)`, returns the inner
/// content. Otherwise returns `None`.
fn strip_scheme<'a>(expr: &'a str, scheme: &str) -> Option<&'a str> {
    let expr = expr.trim();

    let expected_prefix = format!("{}(", scheme);
    if !expr.starts_with(&expected_prefix) {
        return None;
    }

    let inner_start = expected_prefix.len();
    if !expr.ends_with(')') {
        return None;
    }

    let inner_end = expr.len() - 1;
    if inner_end <= inner_start {
        return Some("");
    }

    Some(&expr[inner_start..inner_end])
}

// ═══════════════════════════════════════════════════════════════════════════════
// element() scheme
// ═══════════════════════════════════════════════════════════════════════════════

/// Evaluate an `element()` scheme pointer.
///
/// Syntax: `element(id)` or `element(id/N1/N2/...)`
///
/// * `element(id)` — select the element with the given ID.
/// * `element(id/N)` — select the N-th child (1-indexed) of the element
///   with the given ID.
/// * `element(id/N1/N2/...)` — traverse deeper child levels.
///
/// # Safety
///
/// - `doc` must be NULL or a valid pointer to a live `_xmlDoc`; the lookup
///   walks `(*doc).children` and the node `children`/`next` links via
///   `find_element_by_id` and `nth_child_element`, so every visited node must
///   belong to the live document. The returned node pointer is borrowed from
///   `doc` and must not outlive it.
unsafe fn eval_element_scheme(inner: &str, doc: *mut _xmlDoc) -> Option<*mut _xmlNode> {
    let inner = inner.trim();
    if inner.is_empty() {
        return None;
    }

    // Split on '/'
    let parts: Vec<&str> = inner.split('/').collect();
    if parts.is_empty() {
        return None;
    }

    let id = parts[0].trim();
    if id.is_empty() {
        return None;
    }

    // Find the element with this ID
    let base = unsafe { find_element_by_id(id, doc) }?;

    // If only ID was given, return the element directly
    if parts.len() == 1 {
        return Some(base);
    }

    // Otherwise traverse child indices: element(id/N1/N2/...)
    let mut current = base;
    for &part in &parts[1..] {
        let index_str = part.trim();
        let index: usize = match index_str.parse() {
            Ok(n) if n >= 1 => n,
            _ => return None,
        };

        // Get the N-th child element (1-indexed)
        current = unsafe { nth_child_element(current, index) }?;
    }

    Some(current)
}

/// Get the N-th child element node (1-indexed) of `node`.
///
/// Only counts element nodes (XML_ELEMENT_NODE).
///
/// # Safety
///
/// - `node` must be NULL or a pointer to a valid, live `_xmlNode`; the
///   function follows the `children` and `next` links inside the live tree and
///   reads each visited node's `type_` field.
unsafe fn nth_child_element(node: *mut _xmlNode, n: usize) -> Option<*mut _xmlNode> {
    if node.is_null() {
        return None;
    }

    let mut count = 0usize;
    let mut child = unsafe { (*node).children };

    while !child.is_null() {
        let ty = unsafe { (*child).type_ };
        if ty == XML_ELEMENT_NODE as std::os::raw::c_int {
            count += 1;
            if count == n {
                return Some(child);
            }
        }
        child = unsafe { (*child).next };
    }

    None
}

// ═══════════════════════════════════════════════════════════════════════════════
// Shorthand pointer (bare name as ID)
// ═══════════════════════════════════════════════════════════════════════════════

/// Look up a bare name as an element ID (shorthand pointer).
///
/// Per the XPointer Framework, a shorthand pointer is treated as if it were
/// `element(id)`.
///
/// # Safety
///
/// - `doc` must be NULL or a valid pointer to a live `_xmlDoc`; the lookup
///   delegates to `find_element_by_id`, which walks the document tree through
///   raw node pointers, so the document must stay alive for the call.
unsafe fn shorthand_lookup(name: &str, doc: *mut _xmlDoc) -> Option<*mut _xmlNode> {
    unsafe { find_element_by_id(name, doc) }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Element-by-ID lookup
// ═══════════════════════════════════════════════════════════════════════════════

/// The element holding ID `id`, as libxml2 2.9.14's `xmlXPathIdFunction`
/// finds it for a shorthand pointer: through the document's ID table
/// (`xmlGetID`), so only attributes declared or detected as IDs (a DTD's ID
/// type, `xml:id`, HTML `id`) count.
///
/// # Safety
///
/// - `doc` must be NULL or a valid pointer to a live `_xmlDoc`.
unsafe fn find_element_by_id(id: &str, doc: *mut _xmlDoc) -> Option<*mut _xmlNode> {
    if doc.is_null() || id.is_empty() {
        return None;
    }
    let id_c = std::ffi::CString::new(id).ok()?;
    let attr = unsafe { crate::libxml2::xml::validation::get_id(doc, id_c.as_ptr().cast()) };
    if attr.is_null() {
        return None;
    }
    // xmlXPathGetElementsByIds: an attribute stands for its element.
    let ty = unsafe { (*attr).type_ };
    if ty == XML_ATTRIBUTE_NODE as std::os::raw::c_int {
        let parent = unsafe { (*attr).parent };
        (!parent.is_null()).then_some(parent)
    } else if ty == XML_ELEMENT_NODE as std::os::raw::c_int {
        Some(attr.cast())
    } else {
        None
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

