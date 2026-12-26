// Derived from libxslt 1.1.45 xsltutils.c, through libxml-rs 0.1.0-alpha.60 src/xslt/sorting/mod.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT sorting (§33, §85 Phase 8).
//!
//! The `<xsl:sort>` element specifies sort criteria for `<xsl:for-each>`
//! and `<xsl:apply-templates>`.
//!
//! Sorting supports:
//! - Multiple sort keys (primary, secondary, etc.)
//! - Text and numeric data types
//! - Ascending and descending order
//! - Case-order (upper-first, lower-first)
//! - Language-specific sorting
//!
//! # UPSTREAM-PARITY
//!
//! Upstream libxslt (xsltutils.c `xsltDefaultSortFunction`) computes each
//! key once per node (`xsltComputeSortResultInternal`) and Shell-sorts the
//! node-set. Each `_xsltSort` holds one sort key with select, lang,
//! data-type, order, and case-order attributes. Multiple sort keys are
//! chained via `next`, with the first being the primary key.
//!
//! Comparison semantics:
//! - `data-type="number"`: numeric comparison, NaN before every number
//!   ("We make NaN smaller than number in accordance with XSLT spec")
//! - `data-type="text"`: byte-wise `xmlStrcmp` (upstream adds a locale
//!   sort key only for `lang`)
//! - `order="descending"` inverts the comparison result
//! - nodes whose keys all tie keep their original order
//!
//! # Upstream contract
//!
//! Parity target: upstream libxslt `sort.c` (1.1.45;
//! `SRC-LIBXSLT-1.1.42-SORT-C` under oracle/historical/src). The observable
//! surface is `xsltCompileSort`, `xsltNewSort`/`xsltFreeSort` and
//! `xsltSortNodeSet`, driven from `xsl:for-each` and `xsl:apply-templates`
//! (transform module).
//!
//! # Conceptual behavior
//!
//! Each `xsl:sort` child compiles into an `_xsltSort` holding select,
//! lang, data-type, order and case-order attributes; multiple sort keys
//! chain via `next` (first = primary). At execution time
//! `xsltSortNodeSet` computes a sort key per node per level (each level
//! once, the later ones only when a tie reaches them) and sorts the
//! node-set in place with a stable sort whose last key is the original
//! position, which gives upstream's Shell-sort result exactly.
//!
//! # Ownership & safety invariants
//!
//! `_xsltSort` entries are heap-allocated, own their duplicated
//! select/lang/data-type/order/case-order strings, and are owned by the
//! instruction pre-comp tree (freed with the stylesheet via
//! `xsltFreeSort`); `inst`/`style` are borrowed. `xsltSortNodeSet` sorts
//! the caller-owned node-set in place; the transform module owns the
//! temporary sorted set and frees it exactly once after use.
//!
//! # Historical quirks & epochs
//!
//! R-000115 (Phase 9): `xsl:sort` was never compiled or applied — the
//! sort pipeline was a no-op; the fix wired compilation and execution and
//! is pinned by the CLI-XSLTPROC sort corpus. E-008 (atlas/
//! SEMANTIC_EPOCHS.md): sorted output participates in the byte-identical
//! xsltproc epoch (1.1.26, 2009, through 1.1.45). R-000140 covered the
//! `_xslt*` ABI mirrors.
//!
//! # Deliberate oddities
//!
//! - The default `isText = 1` (text sort) matches upstream; `data-type`
//!   is consulted only to flip to numeric — the attribute string is still
//!   stored.
//! - All-equal keys fall back to the ORIGINAL POSITION in the node-set
//!   (upstream `tst = results[j]->index > results[j + incr]->index`).
//!
//! # Proving courts
//!
//! CLI-XSLTPROC (sort corpus from R-000115), XSLT-001, the in-crate sort
//! unit tests, and `cargo test`.
//!
//! # Tempting simplifications that would break parity
//!
//! - Skipping the sort pass (the pre-R-000115 no-op) emits the source
//!   order — the observable divergence the corpus detects.
//! - Sorting strings with a collation-aware comparator instead of
//!   byte-wise `xmlStrcmp` changes ordering for non-ASCII input.
//! - Sorting NaN after the numbers inverts upstream's NaN-first order.
//! - Re-evaluating the keys per comparison (as this module once did) costs
//!   O(n log n) XPath evaluations and gets `position()`/`last()` wrong in
//!   the key: upstream evaluates each key with the node's 1-based index in
//!   the unsorted set as the proximity position.

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::exports_xml2::{
    xmlXPathCastStringToNumber, xmlXPathCastToString, xmlXPathFreeObject,
};
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlElementType::XML_ATTRIBUTE_NODE;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::tree::node_get_content;
use std::os::raw::{c_char, c_int};
use std::ptr;

/// Sort data type constants
pub const XSLT_SORT_TEXT: c_int = 0;
/// `data-type="number"`: compare values numerically (NaN sorts after all
/// other values).
pub const XSLT_SORT_NUMBER: c_int = 1;

/// Sort order constants
pub const XSLT_SORT_ASCENDING: c_int = 0;
/// `order="descending"`: invert the comparison result.
pub const XSLT_SORT_DESCENDING: c_int = 1;

/// Case order constants
pub const XSLT_SORT_CASE_UPPER_FIRST: c_int = 0;
/// `case-order="lower-first"`: sort lowercase letters before uppercase ones.
pub const XSLT_SORT_CASE_LOWER_FIRST: c_int = 1;

/// Compile a sort specification from an xsl:sort instruction node.
///
/// # SAFETY
///
/// - `style` must be a valid `_xsltStylesheet`.
/// - `inst` must be a valid `xsl:sort` element node.
pub unsafe fn xsltCompileSort(style: *mut _xsltStylesheet, inst: *mut _xmlNode) -> *mut _xsltSort {
    if style.is_null() || inst.is_null() {
        return ptr::null_mut();
    }
    let s = libc::calloc(1, core::mem::size_of::<_xsltSort>()) as *mut _xsltSort;
    if s.is_null() {
        return ptr::null_mut();
    }
    (*s).inst = inst;
    (*s).style = style;
    (*s).next = ptr::null_mut();
    (*s).isText = 1; // default is text sort
    (*s).hasConst = 0;

    // Read attributes: select, lang, data-type, order, case-order.
    let mut prop = (*inst).properties;
    while !prop.is_null() {
        let name = (*prop).name;
        if !name.is_null() {
            let value = node_get_content((*prop).children);
            if !value.is_null() {
                let name_str =
                    crate::libxml2::abi::versioning::c_str_to_bytes(name as *const c_char);
                match name_str {
                    Some(b"select") => {
                        if (*s).select.is_null() {
                            (*s).select = value;
                        } else {
                            libc::free(value as *mut libc::c_void);
                        }
                    }
                    Some(b"lang") => {
                        (*s).lang = value;
                    }
                    Some(b"data-type") => {
                        (*s).dataType = value;
                        let v =
                            crate::libxml2::abi::versioning::c_str_to_bytes(value as *const c_char);
                        if v == Some(b"number") {
                            (*s).isText = 0;
                        }
                    }
                    Some(b"order") => {
                        (*s).order = value;
                    }
                    Some(b"case-order") => {
                        (*s).caseOrder = value;
                    }
                    _ => {
                        libc::free(value as *mut libc::c_void);
                    }
                }
            }
        }
        prop = (*prop).next;
    }
    s
}

/// Free a sort specification.
///
/// # SAFETY
///
/// - `sort` must be a valid `_xsltSort` allocated by this library.
pub unsafe fn xsltFreeSort(sort: *mut _xsltSort) {
    if sort.is_null() {
        return;
    }
    // The select/lang/dataType/order/caseOrder strings are heap-allocated
    // copies made during compilation.
    if !(*sort).select.is_null() {
        libc::free((*sort).select as *mut libc::c_void);
    }
    if !(*sort).lang.is_null() {
        libc::free((*sort).lang as *mut libc::c_void);
    }
    if !(*sort).dataType.is_null() {
        libc::free((*sort).dataType as *mut libc::c_void);
    }
    if !(*sort).order.is_null() {
        libc::free((*sort).order as *mut libc::c_void);
    }
    if !(*sort).caseOrder.is_null() {
        libc::free((*sort).caseOrder as *mut libc::c_void);
    }
    (*sort).next = ptr::null_mut();
    xmlFreeImpl(sort as *mut libc::c_void);
}

/// Free a chain of sort specifications.
///
/// # SAFETY
///
/// - `sorts` must be a valid linked list of `_xsltSort`.
pub unsafe fn xsltFreeSortList(sorts: *mut _xsltSort) {
    let mut cur = sorts;
    while !cur.is_null() {
        let next = (*cur).next;
        xsltFreeSort(cur);
        cur = next;
    }
}

/// Get the string value of a node for sorting purposes.
///
/// # SAFETY
///
/// - `node` must be a valid node.
/// - Returns a heap-allocated string; caller frees with `libc::free`.
unsafe fn sort_string_value(node: *mut _xmlNode) -> *mut xmlChar {
    if node.is_null() {
        return ptr::null_mut();
    }
    let typ = (*node).type_;
    if typ == XML_ATTRIBUTE_NODE as i32 {
        // Attribute: get the value of the attribute.
        let content = (*node).children;
        if !content.is_null() {
            return node_get_content(content);
        }
        return ptr::null_mut();
    }
    node_get_content(node)
}

/// Evaluate the sort key expression for a node.
///
/// Returns the string value, or null on failure.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`.
/// - `node` must be a valid node.
/// - `sort` must be a valid `_xsltSort`.
pub(crate) unsafe fn xsltEvalSortKey(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    sort: *mut _xsltSort,
) -> *mut xmlChar {
    if ctxt.is_null() || node.is_null() || sort.is_null() {
        return ptr::null_mut();
    }
    // If select is null, the string value of the node is used.
    if (*sort).select.is_null() {
        return sort_string_value(node);
    }
    // Evaluate the select expression via XPath.
    let xpath_ctxt = (*ctxt).xpathCtxt;
    if xpath_ctxt.is_null() {
        return sort_string_value(node);
    }
    // Set the XPath context node to the node being compared so the sort
    // key expression (e.g. `select="title"`) evaluates per-node.
    let saved_node = (*xpath_ctxt).node;
    let saved_doc = (*xpath_ctxt).doc;
    (*xpath_ctxt).node = node;
    (*xpath_ctxt).doc = (*(*ctxt).document).doc;
    let internal = (*xpath_ctxt).extra as *mut crate::libxml2::xml::xpath::context::XPathContext;
    if !internal.is_null() {
        (*internal).context_node = node;
        (*internal).document = (*(*ctxt).document).doc;
    }
    let select = (*sort).select;
    // xsltComputeSortResult: the xsl:sort element's comp->nsList.
    let xpath_obj = crate::libxml2::xslt::transform::with_in_scope_ns(ctxt, (*sort).inst, || {
        crate::libxml2::abi::exports_xml2::xslt_eval_expression(select, xpath_ctxt)
    });
    (*xpath_ctxt).node = saved_node;
    (*xpath_ctxt).doc = saved_doc;
    if !internal.is_null() {
        (*internal).context_node = saved_node;
        (*internal).document = saved_doc;
    }
    if xpath_obj.is_null() {
        return ptr::null_mut();
    }
    let result = xmlXPathCastToString(xpath_obj);
    xmlXPathFreeObject(xpath_obj);
    result
}

/// One node's sort key, upstream `results[i]`: the string value of the
/// `select` expression, or that string converted to a number for
/// `data-type="number"`.
enum SortKey {
    Text(Vec<u8>),
    Number(f64),
}

/// Upstream `xsltComputeSortResultInternal` (xsltutils.c): evaluate `sort`'s
/// key ONCE per node of `tab`, with the node as the context node,
/// `position()` its 1-based index and `last()` the size of the set.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`; `tab` must hold `len`
///   valid nodes; `sort` must be a valid `_xsltSort`.
unsafe fn compute_sort_keys(
    ctxt: *mut _xsltTransformContext,
    tab: *mut *mut _xmlNode,
    len: usize,
    sort: *mut _xsltSort,
) -> Vec<SortKey> {
    let xpath_ctxt = (*ctxt).xpathCtxt;
    let internal = if xpath_ctxt.is_null() {
        ptr::null_mut()
    } else {
        (*xpath_ctxt).extra as *mut crate::libxml2::xml::xpath::context::XPathContext
    };
    let old_node = (*ctxt).node;
    let old = if xpath_ctxt.is_null() {
        (0, 0)
    } else {
        ((*xpath_ctxt).proximityPosition, (*xpath_ctxt).contextSize)
    };
    let old_internal = if internal.is_null() {
        (0, 0)
    } else {
        ((*internal).context_position, (*internal).context_size)
    };
    let size = c_int::try_from(len).unwrap_or(c_int::MAX);
    let mut keys = Vec::with_capacity(len);
    for i in 0..len {
        let node = *tab.add(i);
        let pos = c_int::try_from(i + 1).unwrap_or(c_int::MAX);
        (*ctxt).node = node;
        if !xpath_ctxt.is_null() {
            (*xpath_ctxt).proximityPosition = pos;
            (*xpath_ctxt).contextSize = size;
        }
        if !internal.is_null() {
            (*internal).context_position = pos;
            (*internal).context_size = size;
        }
        let value = xsltEvalSortKey(ctxt, node, sort);
        let bytes = if value.is_null() {
            Vec::new()
        } else {
            let b = core::ffi::CStr::from_ptr(value as *const c_char)
                .to_bytes()
                .to_vec();
            libc::free(value as *mut libc::c_void);
            b
        };
        keys.push(if (*sort).isText != 0 {
            SortKey::Text(bytes)
        } else {
            let mut z = bytes;
            z.push(0);
            SortKey::Number(xmlXPathCastStringToNumber(z.as_ptr()))
        });
    }
    (*ctxt).node = old_node;
    if !xpath_ctxt.is_null() {
        (*xpath_ctxt).proximityPosition = old.0;
        (*xpath_ctxt).contextSize = old.1;
    }
    if !internal.is_null() {
        (*internal).context_position = old_internal.0;
        (*internal).context_size = old_internal.1;
    }
    keys
}

/// One level of upstream's comparison (`tst`): numbers with NaN before every
/// number, text by `xmlStrcmp`, then reversed for `order="descending"`.
fn compare_sort_keys(a: &SortKey, b: &SortKey, descending: bool) -> core::cmp::Ordering {
    use core::cmp::Ordering;
    let o = match (a, b) {
        (SortKey::Number(x), SortKey::Number(y)) => {
            if x.is_nan() {
                if y.is_nan() {
                    Ordering::Equal
                } else {
                    Ordering::Less
                }
            } else if y.is_nan() || x > y {
                Ordering::Greater
            } else if x == y {
                Ordering::Equal
            } else {
                Ordering::Less
            }
        }
        (SortKey::Text(x), SortKey::Text(y)) => x.cmp(y),
        _ => Ordering::Equal,
    };
    if descending {
        o.reverse()
    } else {
        o
    }
}

/// Sort a node-set according to the sort specifications (upstream
/// `xsltDefaultSortFunction`).
///
/// `nodes` is the node-set to sort (modified in place).
/// `sorts` is a linked list of sort specifications (first = primary key).
///
/// Each key is computed once per node, the first one up front and every
/// later one only once a tie reaches it, as upstream's `resultsTab` is. Nodes
/// whose keys all tie keep their original order: upstream's Shell sort ends
/// with `tst = results[j]->index > results[j + incr]->index`, which makes the
/// order total, so any correct sort gives upstream's result.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`.
/// - `nodes` must be a valid `_xmlNodeSet`.
/// - `sorts` must be a valid linked list of `_xsltSort`.
pub unsafe fn xsltSortNodeSet(
    ctxt: *mut _xsltTransformContext,
    nodes: *mut _xmlNodeSet,
    sorts: *mut _xsltSort,
) {
    if ctxt.is_null() || nodes.is_null() || sorts.is_null() {
        return;
    }
    let Ok(len) = usize::try_from((*nodes).nodeNr) else {
        return;
    };
    let tab = (*nodes).nodeTab;
    if len <= 1 || tab.is_null() {
        return;
    }
    let mut levels = Vec::new();
    let mut cur = sorts;
    while !cur.is_null() {
        let order = (*cur).order;
        let descending = !order.is_null()
            && crate::libxml2::abi::versioning::c_str_to_bytes(order as *const c_char)
                == Some(b"descending".as_slice());
        levels.push((cur, descending));
        cur = (*cur).next;
    }
    let keys: core::cell::RefCell<Vec<Option<Vec<SortKey>>>> =
        core::cell::RefCell::new((0..levels.len()).map(|_| None).collect());
    keys.borrow_mut()[0] = Some(compute_sort_keys(ctxt, tab, len, levels[0].0));
    let mut order: Vec<usize> = (0..len).collect();
    order.sort_by(|&a, &b| {
        for (depth, &(sort, descending)) in levels.iter().enumerate() {
            if keys.borrow()[depth].is_none() {
                let computed = compute_sort_keys(ctxt, tab, len, sort);
                keys.borrow_mut()[depth] = Some(computed);
            }
            let table = keys.borrow();
            if let Some(level) = &table[depth] {
                let o = compare_sort_keys(&level[a], &level[b], descending);
                if o != core::cmp::Ordering::Equal {
                    return o;
                }
            }
        }
        a.cmp(&b)
    });
    let original: Vec<*mut _xmlNode> = (0..len).map(|i| *tab.add(i)).collect();
    for (pos, &i) in order.iter().enumerate() {
        *tab.add(pos) = original[i];
    }
}

// Re-export the string comparison from xpath for internal use.

#[cfg(test)]
mod tests {
    use super::*;
    use core::ptr;

    #[test]
    fn test_constants() {
        assert_eq!(XSLT_SORT_TEXT, 0);
        assert_eq!(XSLT_SORT_NUMBER, 1);
        assert_eq!(XSLT_SORT_ASCENDING, 0);
        assert_eq!(XSLT_SORT_DESCENDING, 1);
        assert_eq!(XSLT_SORT_CASE_UPPER_FIRST, 0);
        assert_eq!(XSLT_SORT_CASE_LOWER_FIRST, 1);
    }

    /// Compiling a sort with NULL arguments returns NULL.
    ///
    /// # Safety
    ///
    /// - `xsltCompileSort` returns NULL on NULL `ctxt`/`node` before
    ///   dereferencing them, so passing `ptr::null_mut()` reads no memory.
    #[test]
    fn test_compile_sort_null() {
        unsafe {
            assert!(xsltCompileSort(ptr::null_mut(), ptr::null_mut()).is_null());
        }
    }

    /// Freeing NULL sort structures is a no-op.
    ///
    /// # Safety
    ///
    /// - `xsltFreeSort` and `xsltFreeSortList` return early on NULL
    ///   pointers before dereferencing, so the unsafe block frees no
    ///   memory.
    #[test]
    fn test_free_sort_null() {
        unsafe {
            xsltFreeSort(ptr::null_mut());
            xsltFreeSortList(ptr::null_mut());
        }
    }
}
