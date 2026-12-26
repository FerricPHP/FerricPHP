// Derived from libxslt 1.1.39 xsltutils.c and preproc.c, through libxml-rs 0.1.0-alpha.60 src/xslt/sorting/mod.rs. Similarity metric to original: 20%
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT sorting: `<xsl:sort>` under `<xsl:for-each>` and
//! `<xsl:apply-templates>`.
//!
//! # UPSTREAM-PARITY
//!
//! When the stylesheet is compiled, preproc.c xsltSortComp keeps each
//! `xsl:sort`'s data-type, order, case-order and lang in `inst->psvi`
//! ([`xslt_sort_comp`]): a constant value is checked then, with C's
//! warnings ("xsltSortComp: no support for data-type = %s", "invalid value
//! %s for order", which a bad case-order prints with the order's value),
//! and an attribute value template is only marked present. The select is
//! compiled next, by the compiler's walk, and a content is an error
//! ([`xslt_sort_comp_content`]).
//!
//! xsltutils.c xsltDefaultSortFunction ([`xsltSortNodeSet`]) evaluates the
//! templates of each level when it sorts, with xsltDoSortFunction's
//! errors, which stop the transformation; a `lang` gives the context's
//! newLocale (xsltNewLocale: a glibc collation locale), whose genSortKey
//! (xsltStrxfrm) turns each text key into its collation key.
//! xsltComputeSortResultInternal computes each level's keys once per
//! node, with the node as the context node, `position()` its index in the
//! unsorted set and `last()` its size; a key that fails to evaluate stops
//! the transformation.
//!
//! Comparison: numbers with NaN before every number, text by bytes
//! (xmlStrcmp, of the collation keys under a `lang`), reversed for a
//! descending level; a failed key sorts after the others, and on the first
//! level it does not go on to the next; nodes whose keys all tie keep
//! their order. Upstream's Shell sort ends with `tst = results[j]->index >
//! results[j + incr]->index`, which makes the order total, so any correct
//! sort gives its result.
//!
//! # Ownership & safety invariants
//!
//! `_xsltSort` entries are made for each sort by [`xsltCompileSort`] and
//! freed with [`xsltFreeSortList`]; the precomputed data hangs off the
//! instruction and `style->preComps` and is freed with the stylesheet.
//! `xsltSortNodeSet` sorts the caller-owned node-set in place and frees
//! the locales it made.

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::exports_xml2::{
    xmlXPathCastStringToNumber, xmlXPathCastToString, xmlXPathFreeObject,
};
use crate::libxml2::abi::exports_xslt_avt::{xsltEvalAttrValueTemplate, xsltGetNsProp};
use crate::libxml2::abi::exports_xslt_compile::_xsltElemPreComp;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlElementType::XML_ELEMENT_NODE;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::tree::node_get_content;
use crate::libxml2::xslt::errors::transform_error_msg;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_void};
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

/// `XSLT_MAX_SORT` (xsltInternals.h): the most xsl:sort elements one
/// instruction sorts by.
pub(crate) const XSLT_MAX_SORT: usize = 15;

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

// ── preproc.c xsltSortComp ──────────────────────────────────────────────

/// `XSLT_FUNC_SORT` of xsltStyleType (xsltInternals.h).
pub(crate) const XSLT_FUNC_SORT: c_int = 2;

/// The precomputed data of an `xsl:sort` (preproc.c xsltSortComp): the
/// attributes that are no attribute value template, whether each is
/// there (`has_use` is case-order's, as C has it), and the values the
/// constant ones give.
#[repr(C)]
pub(crate) struct XsltSortComp {
    base: _xsltElemPreComp,
    stype: *mut xmlChar,
    has_stype: c_int,
    number: c_int,
    order: *mut xmlChar,
    has_order: c_int,
    descending: c_int,
    case_order: *mut xmlChar,
    has_use: c_int,
    lower_first: c_int,
    lang: *mut xmlChar,
    has_lang: c_int,
}

/// The bytes of a NUL-terminated string (empty for NULL).
unsafe fn cbytes<'a>(s: *const xmlChar) -> &'a [u8] {
    if s.is_null() {
        return &[];
    }
    core::slice::from_raw_parts(s, libc::strlen(s.cast()))
}

/// xsltEvalStaticAttrValueTemplate for `name` (no namespace), owned:
/// (found, the value unless it holds a '{').
unsafe fn static_avt(inst: *mut _xmlNode, name: &CStr) -> (c_int, *mut xmlChar) {
    let expr = xsltGetNsProp(inst, name.as_ptr().cast(), ptr::null());
    if expr.is_null() {
        return (0, ptr::null_mut());
    }
    if cbytes(expr).contains(&b'{') {
        xmlFreeImpl(expr.cast());
        return (1, ptr::null_mut());
    }
    (1, expr)
}

/// The data of `inst` if `inst->psvi` holds an `xsl:sort`'s.
unsafe fn sort_comp_of(inst: *mut _xmlNode) -> *mut XsltSortComp {
    if inst.is_null() {
        return ptr::null_mut();
    }
    let comp = (*inst).psvi.cast::<XsltSortComp>();
    if comp.is_null() || (*comp).base.type_ != XSLT_FUNC_SORT || (*comp).base.inst != inst {
        return ptr::null_mut();
    }
    comp
}

/// xsltStylePreCompute for an `xsl:sort` (xsltSortComp), unless
/// `inst->psvi` is set: `data-type`, `order` and `case-order` are checked
/// when constant, with C's warnings (a bad case-order is reported with
/// the order's value), and `lang` kept. The select and the content are
/// checked by the compiler's walk.
///
/// # Safety
///
/// `style` and `inst` are NULL or valid; `inst` belongs to the stylesheet
/// tree.
pub(crate) unsafe fn xslt_sort_comp(style: *mut _xsltStylesheet, inst: *mut _xmlNode) {
    if style.is_null()
        || inst.is_null()
        || (*inst).type_ != XML_ELEMENT_NODE as c_int
        || !(*inst).psvi.is_null()
    {
        return;
    }
    let comp = libc::calloc(1, core::mem::size_of::<XsltSortComp>()).cast::<XsltSortComp>();
    if comp.is_null() {
        transform_error_msg(
            ptr::null_mut(),
            style,
            ptr::null_mut(),
            b"xsltNewStylePreComp : malloc failed\n",
        );
        (*style).errors += 1;
        return;
    }
    (*comp).base.type_ = XSLT_FUNC_SORT;
    (*comp).base.inst = inst;
    (*comp).base.free = Some(free_sort_comp_entry);
    (*comp).base.next = (*style).preComps.cast();
    (*style).preComps = comp.cast();
    (*inst).psvi = comp.cast();
    let c = &mut *comp;

    (c.has_stype, c.stype) = static_avt(inst, c"data-type");
    if !c.stype.is_null() {
        match cbytes(c.stype) {
            b"text" => c.number = 0,
            b"number" => c.number = 1,
            other => {
                let mut m = b"xsltSortComp: no support for data-type = ".to_vec();
                m.extend_from_slice(other);
                m.push(b'\n');
                transform_error_msg(ptr::null_mut(), style, inst, &m);
                c.number = 0;
                (*style).warnings += 1;
            }
        }
    }
    (c.has_order, c.order) = static_avt(inst, c"order");
    if !c.order.is_null() {
        match cbytes(c.order) {
            b"ascending" => c.descending = 0,
            b"descending" => c.descending = 1,
            other => {
                let mut m = b"xsltSortComp: invalid value ".to_vec();
                m.extend_from_slice(other);
                m.extend_from_slice(b" for order\n");
                transform_error_msg(ptr::null_mut(), style, inst, &m);
                c.descending = 0;
                (*style).warnings += 1;
            }
        }
    }
    (c.has_use, c.case_order) = static_avt(inst, c"case-order");
    if !c.case_order.is_null() {
        match cbytes(c.case_order) {
            b"upper-first" => c.lower_first = 0,
            b"lower-first" => c.lower_first = 1,
            _ => {
                // C prints comp->order here, glibc's "(null)" when unset.
                let mut m = b"xsltSortComp: invalid value ".to_vec();
                if c.order.is_null() {
                    m.extend_from_slice(b"(null)");
                } else {
                    m.extend_from_slice(cbytes(c.order));
                }
                m.extend_from_slice(b" for order\n");
                transform_error_msg(ptr::null_mut(), style, inst, &m);
                c.lower_first = 0;
                (*style).warnings += 1;
            }
        }
    }
    (c.has_lang, c.lang) = static_avt(inst, c"lang");
}

/// xsltSortComp's last check: an `xsl:sort` has no content.
///
/// # Safety
///
/// `style` and `inst` are valid.
pub(crate) unsafe fn xslt_sort_comp_content(style: *mut _xsltStylesheet, inst: *mut _xmlNode) {
    if !(*inst).children.is_null() {
        transform_error_msg(ptr::null_mut(), style, inst, b"xsl:sort : is not empty\n");
        (*style).errors += 1;
    }
}

/// Free an `xsl:sort`'s precomputed data.
///
/// # Safety
///
/// `comp` is NULL or made by [`xslt_sort_comp`].
pub(crate) unsafe fn free_sort_comp(comp: *mut XsltSortComp) {
    if comp.is_null() {
        return;
    }
    let c = &*comp;
    for s in [c.stype, c.order, c.case_order, c.lang] {
        if !s.is_null() {
            xmlFreeImpl(s.cast());
        }
    }
    libc::free(comp.cast());
}

unsafe extern "C" fn free_sort_comp_entry(comp: *mut c_void) {
    free_sort_comp(comp.cast());
}

// ── xsltutils.c xsltDefaultSortFunction ─────────────────────────────────

/// How one level sorts (xsltDefaultSortFunction's `number`, `desc` and
/// `locale`): the constant attributes, or the templates evaluated now,
/// with C's errors for a bad value; with no precomputed data, the
/// attributes as written.
///
/// # Safety
///
/// `ctxt` and `sort` are valid.
unsafe fn level_settings(
    ctxt: *mut _xsltTransformContext,
    sort: *mut _xsltSort,
) -> (bool, bool, *mut c_void) {
    let inst = (*sort).inst;
    let comp = sort_comp_of(inst);
    if comp.is_null() {
        let desc = cbytes((*sort).order) == b"descending";
        return ((*sort).isText == 0, desc, ptr::null_mut());
    }
    let c = &*comp;
    let eval =
        |name: &CStr| xsltEvalAttrValueTemplate(ctxt, inst, name.as_ptr().cast(), ptr::null());
    let number = if c.stype.is_null() && c.has_stype != 0 {
        let stype = eval(c"data-type");
        let mut number = false;
        if !stype.is_null() {
            match cbytes(stype) {
                b"text" => {}
                b"number" => number = true,
                other => {
                    let mut m = b"xsltDoSortFunction: no support for data-type = ".to_vec();
                    m.extend_from_slice(other);
                    m.push(b'\n');
                    transform_error_msg(ctxt, ptr::null_mut(), inst, &m);
                }
            }
            xmlFreeImpl(stype.cast());
        }
        number
    } else {
        c.number != 0
    };
    let desc = if c.order.is_null() && c.has_order != 0 {
        let order = eval(c"order");
        let mut desc = false;
        if !order.is_null() {
            match cbytes(order) {
                b"ascending" => {}
                b"descending" => desc = true,
                other => {
                    let mut m = b"xsltDoSortFunction: invalid value ".to_vec();
                    m.extend_from_slice(other);
                    m.extend_from_slice(b" for order\n");
                    transform_error_msg(ctxt, ptr::null_mut(), inst, &m);
                }
            }
            xmlFreeImpl(order.cast());
        }
        desc
    } else {
        c.descending != 0
    };
    let (lang, owned) = if c.lang.is_null() && c.has_lang != 0 {
        (eval(c"lang"), true)
    } else {
        (c.lang, false)
    };
    let locale = if lang.is_null() {
        ptr::null_mut()
    } else {
        let locale = new_locale(ctxt, lang, c.lower_first);
        if owned {
            xmlFreeImpl(lang.cast());
        }
        locale
    };
    (number, desc, locale)
}

/// `ctxt->newLocale`, xsltNewLocale unless the caller set its own.
///
/// # Safety
///
/// `ctxt` is valid; `lang` a NUL-terminated string.
unsafe fn new_locale(
    ctxt: *mut _xsltTransformContext,
    lang: *const xmlChar,
    lower_first: c_int,
) -> *mut c_void {
    let f = (*ctxt).newLocale;
    if f.is_null() {
        return crate::libxml2::abi::exports_xslt_util::xsltNewLocale(lang, lower_first);
    }
    // SAFETY: the field holds an xsltNewLocaleFunc (xsltSetCtxtLocaleHandlers).
    let f = core::mem::transmute::<
        *mut c_void,
        crate::libxml2::abi::exports_xslt_compile::xsltNewLocaleFunc,
    >(f);
    f(lang, lower_first)
}

/// `ctxt->freeLocale`, xsltFreeLocale unless the caller set its own.
///
/// # Safety
///
/// `ctxt` is valid; `locale` made by [`new_locale`].
unsafe fn free_locale(ctxt: *mut _xsltTransformContext, locale: *mut c_void) {
    let f = (*ctxt).freeLocale;
    if f.is_null() {
        crate::libxml2::abi::exports_xslt_util::xsltFreeLocale(locale);
        return;
    }
    // SAFETY: the field holds an xsltFreeLocaleFunc (xsltSetCtxtLocaleHandlers).
    let f = core::mem::transmute::<
        *mut c_void,
        crate::libxml2::abi::exports_xslt_compile::xsltFreeLocaleFunc,
    >(f);
    f(locale);
}

/// `ctxt->genSortKey`, xsltStrxfrm unless the caller set its own.
///
/// # Safety
///
/// `ctxt` is valid; `locale` made by [`new_locale`]; `s` NUL-terminated.
unsafe fn gen_sort_key(
    ctxt: *mut _xsltTransformContext,
    locale: *mut c_void,
    s: *const xmlChar,
) -> *mut xmlChar {
    let f = (*ctxt).genSortKey;
    if f.is_null() {
        return crate::libxml2::abi::exports_xslt_util::xsltStrxfrm(locale, s);
    }
    // SAFETY: the field holds an xsltGenSortKeyFunc (xsltSetCtxtLocaleHandlers).
    let f = core::mem::transmute::<
        *mut c_void,
        crate::libxml2::abi::exports_xslt_compile::xsltGenSortKeyFunc,
    >(f);
    f(locale, s)
}

// ── xsltutils.c xsltComputeSortResultInternal ───────────────────────────

/// The value of `sort`'s select for `node` (its default `.`), as an
/// object the caller frees; NULL when the evaluation fails.
///
/// # SAFETY
///
/// - `ctxt`, `node` and `sort` are valid.
unsafe fn eval_sort_select(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    sort: *mut _xsltSort,
) -> *mut _xmlXPathObject {
    let xpath_ctxt = (*ctxt).xpathCtxt;
    if xpath_ctxt.is_null() {
        return ptr::null_mut();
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
    let select = if (*sort).select.is_null() {
        c".".as_ptr().cast::<xmlChar>()
    } else {
        (*sort).select
    };
    // xsltComputeSortResult: the xsl:sort element's comp->nsList.
    let obj = crate::libxml2::xslt::transform::with_in_scope_ns(ctxt, (*sort).inst, || {
        crate::libxml2::abi::exports_xml2::xslt_eval_expression(select, xpath_ctxt)
    });
    (*xpath_ctxt).node = saved_node;
    (*xpath_ctxt).doc = saved_doc;
    if !internal.is_null() {
        (*internal).context_node = saved_node;
        (*internal).document = saved_doc;
    }
    obj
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
    let obj = eval_sort_select(ctxt, node, sort);
    if obj.is_null() {
        return ptr::null_mut();
    }
    let result = xmlXPathCastToString(obj);
    xmlXPathFreeObject(obj);
    result
}

/// One node's sort key, upstream `results[i]`: the string value of the
/// `select` expression (its collation key under a `lang`), or that string
/// converted to a number for `data-type="number"`.
enum SortKey {
    Text(Vec<u8>),
    Number(f64),
}

/// Upstream `xsltComputeSortResultInternal` (xsltutils.c): evaluate `sort`'s
/// key ONCE per node of `tab`, with the node as the context node,
/// `position()` its 1-based index and `last()` the size of the set. A
/// failed evaluation has no key and stops the transformation.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`; `tab` must hold `len`
///   valid nodes; `sort` must be a valid `_xsltSort`; `locale` NULL or
///   made by the context's newLocale.
unsafe fn compute_sort_keys(
    ctxt: *mut _xsltTransformContext,
    tab: *mut *mut _xmlNode,
    len: usize,
    sort: *mut _xsltSort,
    number: bool,
    locale: *mut c_void,
) -> Vec<Option<SortKey>> {
    let xpath_ctxt = (*ctxt).xpathCtxt;
    let internal = if xpath_ctxt.is_null() {
        ptr::null_mut()
    } else {
        (*xpath_ctxt).extra as *mut crate::libxml2::xml::xpath::context::XPathContext
    };
    let old_node = (*ctxt).node;
    let old_inst = (*ctxt).inst;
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
        (*ctxt).inst = (*sort).inst;
        (*ctxt).node = node;
        if !xpath_ctxt.is_null() {
            (*xpath_ctxt).proximityPosition = pos;
            (*xpath_ctxt).contextSize = size;
        }
        if !internal.is_null() {
            (*internal).context_position = pos;
            (*internal).context_size = size;
        }
        let obj = eval_sort_select(ctxt, node, sort);
        if obj.is_null() {
            (*ctxt).state = crate::libxml2::xslt::transform::XSLT_STATE_STOPPED;
            keys.push(None);
            continue;
        }
        let value = xmlXPathCastToString(obj);
        xmlXPathFreeObject(obj);
        let mut bytes = cbytes(value).to_vec();
        if number {
            if !value.is_null() {
                xmlFreeImpl(value.cast());
            }
            bytes.push(0);
            keys.push(Some(SortKey::Number(xmlXPathCastStringToNumber(
                bytes.as_ptr(),
            ))));
            continue;
        }
        if !locale.is_null() && !value.is_null() {
            let key = gen_sort_key(ctxt, locale, value);
            if key.is_null() {
                transform_error_msg(
                    ctxt,
                    ptr::null_mut(),
                    (*sort).inst,
                    b"xsltComputeSortResult: sort key is null\n",
                );
            } else {
                bytes = cbytes(key).to_vec();
                xmlFreeImpl(key.cast());
            }
        }
        if !value.is_null() {
            xmlFreeImpl(value.cast());
        }
        keys.push(Some(SortKey::Text(bytes)));
    }
    (*ctxt).node = old_node;
    (*ctxt).inst = old_inst;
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
/// Each level's data type, order and language come first, the templates
/// among them evaluated now; each key is computed once per node, the first
/// one up front and every later one only once a tie reaches it, as
/// upstream's `resultsTab` is. Nodes whose keys all tie keep their original
/// order: upstream's Shell sort ends with `tst = results[j]->index >
/// results[j + incr]->index`, which makes the order total, so any correct
/// sort gives upstream's result. A node whose key failed sorts after the
/// others, without going down a level on the first key, as there.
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
    use core::cmp::Ordering;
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
    // xsltDefaultSortFunction: XSLT_MAX_SORT sorts or more (which
    // transform.c reports) leave the list as it is.
    let mut nbsorts = 0;
    let mut cur = sorts;
    while !cur.is_null() {
        nbsorts += 1;
        cur = (*cur).next;
    }
    if nbsorts >= XSLT_MAX_SORT {
        return;
    }
    let mut levels = Vec::new();
    let mut cur = sorts;
    while !cur.is_null() {
        let (number, descending, locale) = level_settings(ctxt, cur);
        levels.push((cur, number, descending, locale));
        cur = (*cur).next;
    }
    let keys: core::cell::RefCell<Vec<Option<Vec<Option<SortKey>>>>> =
        core::cell::RefCell::new((0..levels.len()).map(|_| None).collect());
    let (first, number, _, locale) = levels[0];
    keys.borrow_mut()[0] = Some(compute_sort_keys(ctxt, tab, len, first, number, locale));
    let mut order: Vec<usize> = (0..len).collect();
    order.sort_by(|&a, &b| {
        for (depth, &(sort, number, descending, locale)) in levels.iter().enumerate() {
            if keys.borrow()[depth].is_none() {
                let computed = compute_sort_keys(ctxt, tab, len, sort, number, locale);
                keys.borrow_mut()[depth] = Some(computed);
            }
            let table = keys.borrow();
            let Some(level) = &table[depth] else {
                break;
            };
            match (&level[a], &level[b]) {
                (Some(x), Some(y)) => {
                    let o = compare_sort_keys(x, y, descending);
                    if o != Ordering::Equal {
                        return o;
                    }
                }
                (None, Some(_)) => return Ordering::Greater,
                (Some(_), None) => return Ordering::Less,
                (None, None) if depth == 0 => break,
                (None, None) => {}
            }
        }
        a.cmp(&b)
    });
    let original: Vec<*mut _xmlNode> = (0..len).map(|i| *tab.add(i)).collect();
    for (pos, &i) in order.iter().enumerate() {
        *tab.add(pos) = original[i];
    }
    for &(_, _, _, locale) in &levels {
        if !locale.is_null() {
            free_locale(ctxt, locale);
        }
    }
}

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
