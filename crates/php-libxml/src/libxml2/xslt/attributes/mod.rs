// Derived from libxslt 1.1.39 attributes.c (unchanged in 1.1.45). Similarity metric to original: 41%
// Also draws on the xsltAttributeComp of preproc.c, through libxml-rs 0.1.0-alpha.60 src/xslt/attributes/mod.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT attribute sets and `xsl:attribute`, as libxslt 1.1.39 attributes.c.
//!
//! `xsl:attribute-set` elements go into `style->attributeSets`, a real
//! libxml2 hash keyed by (local name, namespace URI). A set keeps its
//! `xsl:attribute` children and the sets its `use-attribute-sets` names;
//! [`xsltResolveStylesheetAttributeSet`] merges those in, and the sets of
//! the same name from imported stylesheets, at the end of the principal
//! stylesheet's compilation, and moves every imported set into the
//! principal's table. A merge keeps the attributes already in the set and
//! adds those whose compiled (name, namespace) pair is new; as C compares
//! the dictionary pointers of the static name and namespace, two attribute
//! value templates (no static name) count as one name.
//!
//! Each `xsl:attribute` gets its precomputed data in `inst->psvi`, as
//! preproc.c xsltAttributeComp makes it: whether the name and namespace
//! attributes are there, and their values when they are not attribute
//! value templates. [`xslt_attribute`] is C's xsltAttribute: it reports the
//! same errors, finds or declares the namespace through
//! xsltGetSpecialNamespace and sets the attribute with xmlSetNsProp.

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::exports_xml2::{
    xmlGetNsProp, xmlHashAddEntry2, xmlHashCreate, xmlHashFree, xmlHashLookup2,
    xmlHashRemoveEntry2, xmlHashScanFull, xmlSearchNs, xmlSetNsProp, xmlValidateQName,
};
use crate::libxml2::abi::exports_xslt_apply::xsltNextImport;
use crate::libxml2::abi::exports_xslt_avt::{xsltGetNsProp, xsltGetSpecialNamespace};
use crate::libxml2::abi::exports_xslt_compile::_xsltElemPreComp;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::abi::types::*;
use std::ffi::c_void;
use std::os::raw::{c_char, c_int};
use std::ptr;

/// The XSLT namespace (xslt.h XSLT_NAMESPACE), NUL-terminated.
const XSLT_NAMESPACE: &[u8] = b"http://www.w3.org/1999/XSL/Transform\0";
/// The XML namespace (tree.h XML_XML_NAMESPACE).
const XML_XML_NAMESPACE: &[u8] = b"http://www.w3.org/XML/1998/namespace";
/// The namespace of namespace declarations.
const XMLNS_NAMESPACE: &[u8] = b"http://www.w3.org/2000/xmlns/";

/// `XSLT_FUNC_ATTRIBUTE` of the non-refactored `xsltStyleType` enum.
pub(crate) const XSLT_FUNC_ATTRIBUTE: c_int = 5;

const ATTRSET_UNRESOLVED: c_int = 0;
const ATTRSET_RESOLVING: c_int = 1;
const ATTRSET_RESOLVED: c_int = 2;

/// The depth past which xsltResolveAttrSet stops.
const MAX_RESOLVE_DEPTH: c_int = 100;

/// `xsltAttrElem`: an `xsl:attribute` of a set.
#[repr(C)]
struct XsltAttrElem {
    next: *mut XsltAttrElem,
    attr: *mut _xmlNode,
}

/// `xsltUseAttrSet`: a set named by `use-attribute-sets`. The names are
/// owned here (C's come from the dictionary).
#[repr(C)]
struct XsltUseAttrSet {
    next: *mut XsltUseAttrSet,
    ncname: *mut xmlChar,
    ns: *mut xmlChar,
}

/// `xsltAttrSet`.
#[repr(C)]
struct XsltAttrSet {
    state: c_int,
    attrs: *mut XsltAttrElem,
    use_attr_sets: *mut XsltUseAttrSet,
}

/// `xsltAttrSetContext`.
#[repr(C)]
struct XsltAttrSetContext {
    top_style: *mut _xsltStylesheet,
    style: *mut _xsltStylesheet,
    error: c_int,
}

/// The old-style `xsltStylePreComp` of an `xsl:attribute`, with the fields
/// xsltAttributeComp sets. `name` and `ns` are owned (C's come from the
/// stylesheet dictionary) and NULL for an attribute value template.
#[repr(C)]
pub(crate) struct XsltAttributeComp {
    base: _xsltElemPreComp,
    has_name: c_int,
    name: *mut xmlChar,
    has_ns: c_int,
    ns: *mut xmlChar,
}

// ───────────────────────────── helpers ─────────────────────────────

/// The bytes of a NUL-terminated string (empty for NULL).
unsafe fn cbytes<'a>(s: *const xmlChar) -> &'a [u8] {
    if s.is_null() {
        return &[];
    }
    core::slice::from_raw_parts(s, libc::strlen(s.cast()))
}

/// A malloc'ed copy of `bytes`, NUL-terminated.
unsafe fn dup_bytes(bytes: &[u8]) -> *mut xmlChar {
    crate::libxml2::xml::string::bytes_to_xmlstr(bytes)
}

/// Free a string allocated by [`dup_bytes`] or the tree (NULL is fine).
unsafe fn free_str(s: *mut xmlChar) {
    if !s.is_null() {
        xmlFreeImpl(s.cast());
    }
}

/// Two optional strings compared as C compares dictionary pointers.
unsafe fn same_str(a: *const xmlChar, b: *const xmlChar) -> bool {
    match (a.is_null(), b.is_null()) {
        (true, true) => true,
        (false, false) => cbytes(a) == cbytes(b),
        _ => false,
    }
}

/// IS_BLANK (libxml2's IS_BLANK_CH).
fn is_blank(c: u8) -> bool {
    matches!(c, 0x20 | 0x09 | 0x0A | 0x0D)
}

/// xsltSplitQName for an owned result: (prefix, local name).
fn split_qname(qname: &[u8]) -> (Option<&[u8]>, &[u8]) {
    if qname.first() == Some(&b':') {
        return (None, qname);
    }
    match qname.iter().position(|&b| b == b':') {
        Some(i) => (Some(&qname[..i]), &qname[i + 1..]),
        None => (None, qname),
    }
}

/// `bytes` with a terminating NUL, for the C calls.
fn nul(bytes: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(bytes.len() + 1);
    v.extend_from_slice(bytes);
    v.push(0);
    v
}

/// xsltTransformError with a message formatted by the caller.
unsafe fn transform_error(
    ctxt: *mut _xsltTransformContext,
    style: *mut _xsltStylesheet,
    node: *mut _xmlNode,
    msg: &[u8],
) {
    let m = nul(msg);
    crate::libxml2::xslt::errors::xsltTransformError(ctxt, style, node, m.as_ptr().cast());
}

/// xsltGenericError(xsltGenericErrorContext, msg): the message alone, with
/// no context line.
unsafe fn generic_error(msg: &[u8]) {
    let m = nul(msg);
    match crate::libxml2::abi::data_globals::xsltGenericError {
        Some(handler) => {
            // The C handler is variadic; the message goes as the argument
            // of a "%s" format so that a '%' in a name stays literal.
            let hv: unsafe extern "C" fn(*mut c_void, *const c_char, ...) =
                core::mem::transmute(handler);
            hv(
                crate::libxml2::abi::data_globals::xsltGenericErrorContext,
                c"%s".as_ptr(),
                m.as_ptr().cast::<c_char>(),
            );
        }
        None => {
            let _ = libc::write(2, msg.as_ptr().cast(), msg.len());
        }
    }
}

/// Whether `node` is the XSLT element `name` (IS_XSLT_ELEM && IS_XSLT_NAME).
unsafe fn is_xslt_named(node: *mut _xmlNode, name: &[u8]) -> bool {
    is_xslt_elem(node) && cbytes((*node).name) == name
}

/// IS_XSLT_ELEM.
unsafe fn is_xslt_elem(node: *mut _xmlNode) -> bool {
    !node.is_null()
        && (*node).type_ == XML_ELEMENT_NODE as c_int
        && !(*node).ns.is_null()
        && cbytes((*(*node).ns).href) == &XSLT_NAMESPACE[..XSLT_NAMESPACE.len() - 1]
}

/// xsltEvalAttrValueTemplate(ctxt, inst, name, XSLT_NAMESPACE), on the
/// transformation's current node. `name` is NUL-terminated.
unsafe fn eval_attr_value_template(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
    name: &[u8],
) -> *mut xmlChar {
    let expr = xsltGetNsProp(inst, name.as_ptr(), XSLT_NAMESPACE.as_ptr());
    if expr.is_null() {
        return ptr::null_mut();
    }
    let ret = crate::libxml2::xslt::transform::eval_avt(ctxt, expr);
    xmlFreeImpl(expr.cast());
    ret
}

// ─────────────────────── lists (attributes.c) ───────────────────────

unsafe fn new_attr_elem(attr: *mut _xmlNode) -> *mut XsltAttrElem {
    let cur = libc::calloc(1, core::mem::size_of::<XsltAttrElem>()).cast::<XsltAttrElem>();
    if cur.is_null() {
        generic_error(b"xsltNewAttrElem : malloc failed\n");
        return ptr::null_mut();
    }
    (*cur).attr = attr;
    cur
}

unsafe fn free_attr_elem_list(mut list: *mut XsltAttrElem) {
    while !list.is_null() {
        let next = (*list).next;
        libc::free(list.cast());
        list = next;
    }
}

/// xsltAddAttrElemList: append `attr`.
unsafe fn add_attr_elem_list(list: *mut XsltAttrElem, attr: *mut _xmlNode) -> *mut XsltAttrElem {
    if attr.is_null() {
        return list;
    }
    if list.is_null() {
        return new_attr_elem(attr);
    }
    let mut cur = list;
    while !(*cur).next.is_null() {
        cur = (*cur).next;
    }
    (*cur).next = new_attr_elem(attr);
    list
}

unsafe fn new_use_attr_set(ncname: &[u8], ns: *const xmlChar) -> *mut XsltUseAttrSet {
    let cur = libc::calloc(1, core::mem::size_of::<XsltUseAttrSet>()).cast::<XsltUseAttrSet>();
    if cur.is_null() {
        generic_error(b"xsltNewUseAttrSet : malloc failed\n");
        return ptr::null_mut();
    }
    (*cur).ncname = dup_bytes(ncname);
    (*cur).ns = if ns.is_null() {
        ptr::null_mut()
    } else {
        dup_bytes(cbytes(ns))
    };
    cur
}

unsafe fn free_use_attr_set(use_: *mut XsltUseAttrSet) {
    free_str((*use_).ncname);
    free_str((*use_).ns);
    libc::free(use_.cast());
}

unsafe fn free_use_attr_set_list(mut list: *mut XsltUseAttrSet) {
    while !list.is_null() {
        let next = (*list).next;
        free_use_attr_set(list);
        list = next;
    }
}

/// xsltAddUseAttrSetList: append (ncname, ns) unless it is there.
unsafe fn add_use_attr_set_list(
    list: *mut XsltUseAttrSet,
    ncname: &[u8],
    ns: *const xmlChar,
) -> *mut XsltUseAttrSet {
    if list.is_null() {
        return new_use_attr_set(ncname, ns);
    }
    let mut cur = list;
    loop {
        if cbytes((*cur).ncname) == ncname && same_str((*cur).ns, ns) {
            return list;
        }
        if (*cur).next.is_null() {
            (*cur).next = new_use_attr_set(ncname, ns);
            return list;
        }
        cur = (*cur).next;
    }
}

unsafe fn new_attr_set() -> *mut XsltAttrSet {
    let cur = libc::calloc(1, core::mem::size_of::<XsltAttrSet>()).cast::<XsltAttrSet>();
    if cur.is_null() {
        generic_error(b"xsltNewAttrSet : malloc failed\n");
    }
    cur
}

unsafe fn free_attr_set(set: *mut XsltAttrSet) {
    if set.is_null() {
        return;
    }
    free_attr_elem_list((*set).attrs);
    free_use_attr_set_list((*set).use_attr_sets);
    libc::free(set.cast());
}

/// The precomputed data of an `xsl:attribute`, if `attr->psvi` holds it.
unsafe fn attribute_comp_of(attr: *mut _xmlNode) -> *mut XsltAttributeComp {
    let comp = (*attr).psvi.cast::<XsltAttributeComp>();
    if comp.is_null() || (*comp).base.type_ != XSLT_FUNC_ATTRIBUTE || (*comp).base.inst != attr {
        return ptr::null_mut();
    }
    comp
}

/// xsltMergeAttrSets: add the attributes of `other` whose compiled (name,
/// namespace) is not in `set` yet.
unsafe fn merge_attr_sets(set: *mut XsltAttrSet, other: *mut XsltAttrSet) {
    let mut old = (*other).attrs;
    while !old.is_null() {
        let old_comp = attribute_comp_of((*old).attr);
        let mut cur = (*set).attrs;
        let mut add = true;
        while !cur.is_null() {
            let cur_comp = attribute_comp_of((*cur).attr);
            if !cur_comp.is_null()
                && !old_comp.is_null()
                && same_str((*cur_comp).name, (*old_comp).name)
                && same_str((*cur_comp).ns, (*old_comp).ns)
            {
                add = false;
                break;
            }
            if (*cur).next.is_null() {
                break;
            }
            cur = (*cur).next;
        }
        if add {
            if cur.is_null() {
                (*set).attrs = new_attr_elem((*old).attr);
            } else {
                (*cur).next = new_attr_elem((*old).attr);
            }
        }
        old = (*old).next;
    }
}

// ─────────────────── xsltAttributeComp (preproc.c) ───────────────────

/// xsltEvalStaticAttrValueTemplate for `name` (no namespace), owned:
/// (found, the value unless it holds a '{').
unsafe fn static_avt(inst: *mut _xmlNode, name: &[u8]) -> (c_int, *mut xmlChar) {
    let n = nul(name);
    let expr = xsltGetNsProp(inst, n.as_ptr(), ptr::null());
    if expr.is_null() {
        return (0, ptr::null_mut());
    }
    if cbytes(expr).contains(&b'{') {
        xmlFreeImpl(expr.cast());
        return (1, ptr::null_mut());
    }
    (1, expr)
}

/// Build the precomputed data of `inst`, reporting compile errors when
/// `style` is given (xsltAttributeComp).
unsafe fn new_attribute_comp(
    style: *mut _xsltStylesheet,
    inst: *mut _xmlNode,
) -> *mut XsltAttributeComp {
    let comp =
        libc::calloc(1, core::mem::size_of::<XsltAttributeComp>()).cast::<XsltAttributeComp>();
    if comp.is_null() {
        if !style.is_null() {
            transform_error(
                ptr::null_mut(),
                style,
                ptr::null_mut(),
                b"xsltNewStylePreComp : malloc failed\n",
            );
            (*style).errors += 1;
        }
        return ptr::null_mut();
    }
    (*comp).base.type_ = XSLT_FUNC_ATTRIBUTE;
    (*comp).base.inst = inst;
    (*comp).base.free = Some(free_attribute_comp_entry);
    let (has_name, name) = static_avt(inst, b"name");
    (*comp).has_name = has_name;
    (*comp).name = name;
    if has_name == 0 {
        if !style.is_null() {
            transform_error(
                ptr::null_mut(),
                style,
                inst,
                b"XSLT-attribute: The attribute 'name' is missing.\n",
            );
            (*style).errors += 1;
        }
        return comp;
    }
    let (has_ns, ns) = static_avt(inst, b"namespace");
    (*comp).has_ns = has_ns;
    (*comp).ns = ns;
    if name.is_null() {
        return comp;
    }
    let qname = cbytes(name);
    if xmlValidateQName(name, 0) != 0 {
        if !style.is_null() {
            let mut m = b"xsl:attribute: The value '".to_vec();
            m.extend_from_slice(qname);
            m.extend_from_slice(b"' of the attribute 'name' is not a valid QName.\n");
            transform_error(ptr::null_mut(), style, inst, &m);
            (*style).errors += 1;
        }
    } else if qname == b"xmlns" {
        if !style.is_null() {
            transform_error(
                ptr::null_mut(),
                style,
                inst,
                b"xsl:attribute: The attribute name 'xmlns' is not allowed.\n",
            );
            (*style).errors += 1;
        }
    } else if let (Some(prefix), _) = split_qname(qname) {
        if has_ns == 0 {
            let p = nul(prefix);
            let found = xmlSearchNs((*inst).doc, inst, p.as_ptr());
            if found.is_null() {
                if !style.is_null() {
                    let mut m = b"xsl:attribute: The prefixed QName '".to_vec();
                    m.extend_from_slice(qname);
                    m.extend_from_slice(
                        b"' has no namespace binding in scope in the stylesheet; this is an \
                          error, since the namespace was not specified by the instruction \
                          itself.\n",
                    );
                    transform_error(ptr::null_mut(), style, inst, &m);
                    (*style).errors += 1;
                }
            } else {
                (*comp).ns = dup_bytes(cbytes((*found).href));
                (*comp).has_ns = 1;
            }
        }
    }
    comp
}

/// Free the precomputed data of an `xsl:attribute`.
///
/// # Safety
///
/// `comp` was made by [`xslt_attribute_comp`].
pub(crate) unsafe fn free_attribute_comp(comp: *mut XsltAttributeComp) {
    if comp.is_null() {
        return;
    }
    free_str((*comp).name);
    free_str((*comp).ns);
    libc::free(comp.cast());
}

unsafe extern "C" fn free_attribute_comp_entry(comp: *mut c_void) {
    free_attribute_comp(comp.cast());
}

/// xsltStylePreCompute for an `xsl:attribute`: xsltAttributeComp, unless
/// `inst->psvi` is set already. The data goes on `style->preComps` and in
/// `inst->psvi`. Returns whether it was computed now.
///
/// # Safety
///
/// `style` and `inst` are valid; `inst` belongs to the stylesheet tree.
pub(crate) unsafe fn xslt_attribute_comp(style: *mut _xsltStylesheet, inst: *mut _xmlNode) -> bool {
    if style.is_null() || inst.is_null() || (*inst).type_ != XML_ELEMENT_NODE as c_int {
        return false;
    }
    if !(*inst).psvi.is_null() {
        return false;
    }
    let comp = new_attribute_comp(style, inst);
    if comp.is_null() {
        return false;
    }
    (*comp).base.next = (*style).preComps.cast();
    (*style).preComps = comp.cast();
    (*inst).psvi = comp.cast();
    true
}

// ───────────────────── module interfaces ─────────────────────

/// xsltParseStylesheetAttributeSet: compile an `xsl:attribute-set`.
///
/// # Safety
///
/// `style` and `cur` are NULL or valid; `cur` is in `style->doc`.
pub unsafe fn xslt_parse_stylesheet_attribute_set(style: *mut _xsltStylesheet, cur: *mut _xmlNode) {
    if cur.is_null() || style.is_null() || (*cur).type_ != XML_ELEMENT_NODE as c_int {
        return;
    }
    let value = xmlGetNsProp(cur, c"name".as_ptr().cast(), ptr::null());
    if value.is_null() || *value == 0 {
        generic_error(b"xsl:attribute-set : name is missing\n");
        free_str(value);
        return;
    }
    if xmlValidateQName(value, 0) != 0 {
        let mut m = b"xsl:attribute-set : The name '".to_vec();
        m.extend_from_slice(cbytes(value));
        m.extend_from_slice(b"' is not a valid QName.\n");
        transform_error(ptr::null_mut(), style, cur, &m);
        (*style).errors += 1;
        free_str(value);
        return;
    }
    let qname = cbytes(value).to_vec();
    free_str(value);
    let (prefix, ncname) = split_qname(&qname);
    let mut ns_uri: *const xmlChar = ptr::null();
    if let Some(prefix) = prefix {
        let p = nul(prefix);
        let ns = xmlSearchNs((*style).doc, cur, p.as_ptr());
        if ns.is_null() {
            let mut m = b"xsl:attribute-set : No namespace found for QName '".to_vec();
            m.extend_from_slice(prefix);
            m.push(b':');
            m.extend_from_slice(ncname);
            m.extend_from_slice(b"'\n");
            transform_error(ptr::null_mut(), style, cur, &m);
            (*style).errors += 1;
            return;
        }
        ns_uri = (*ns).href;
    }
    if (*style).attributeSets.is_null() {
        (*style).attributeSets = xmlHashCreate(10);
    }
    if (*style).attributeSets.is_null() {
        return;
    }
    let ncname_c = nul(ncname);
    let mut set =
        xmlHashLookup2((*style).attributeSets, ncname_c.as_ptr(), ns_uri).cast::<XsltAttrSet>();
    if set.is_null() {
        set = new_attr_set();
        if set.is_null()
            || xmlHashAddEntry2(
                (*style).attributeSets,
                ncname_c.as_ptr(),
                ns_uri,
                set.cast(),
            ) < 0
        {
            generic_error(b"memory error\n");
            free_attr_set(set);
            return;
        }
    }

    // The content: xsl:attribute elements only.
    let mut child = (*cur).children;
    while !child.is_null() {
        if (*child).type_ != XML_ELEMENT_NODE as c_int
            || (*child).ns.is_null()
            || !is_xslt_elem(child)
        {
            if (*child).type_ == XML_ELEMENT_NODE as c_int {
                let mut m = b"xsl:attribute-set : unexpected child ".to_vec();
                m.extend_from_slice(cbytes((*child).name));
                m.push(b'\n');
                transform_error(ptr::null_mut(), style, child, &m);
            } else {
                transform_error(
                    ptr::null_mut(),
                    style,
                    child,
                    b"xsl:attribute-set : child of unexpected type\n",
                );
            }
        } else if !is_xslt_named(child, b"attribute") {
            let mut m = b"xsl:attribute-set : unexpected child xsl:".to_vec();
            m.extend_from_slice(cbytes((*child).name));
            m.push(b'\n');
            transform_error(ptr::null_mut(), style, child, &m);
        } else {
            // xsltStylePreCompute, then xsltParseTemplateContent: the
            // content's instructions are checked once, as the attribute.
            if xslt_attribute_comp(style, child) && !(*child).children.is_null() {
                crate::libxml2::xslt::compiler::precompute_content(style, (*child).children);
            }
            if (*child).psvi.is_null() {
                let mut m = b"xsl:attribute-set : internal error, attribute ".to_vec();
                m.extend_from_slice(cbytes((*child).name));
                m.extend_from_slice(b" not compiled\n");
                transform_error(ptr::null_mut(), style, child, &m);
            } else {
                (*set).attrs = add_attr_elem_list((*set).attrs, child);
            }
        }
        child = (*child).next;
    }

    // use-attribute-sets.
    let value = xmlGetNsProp(cur, c"use-attribute-sets".as_ptr().cast(), ptr::null());
    if value.is_null() {
        return;
    }
    let list = cbytes(value).to_vec();
    free_str(value);
    let mut i = 0;
    while i < list.len() {
        while i < list.len() && is_blank(list[i]) {
            i += 1;
        }
        if i >= list.len() {
            break;
        }
        let start = i;
        while i < list.len() && !is_blank(list[i]) {
            i += 1;
        }
        let token = &list[start..i];
        let token_c = nul(token);
        if xmlValidateQName(token_c.as_ptr(), 0) != 0 {
            let mut m = b"xsl:attribute-set : The name '".to_vec();
            m.extend_from_slice(token);
            m.extend_from_slice(b"' in use-attribute-sets is not a valid QName.\n");
            transform_error(ptr::null_mut(), style, cur, &m);
            (*style).errors += 1;
            return;
        }
        let (prefix2, ncname2) = split_qname(token);
        let mut ns_uri2: *const xmlChar = ptr::null();
        if let Some(prefix2) = prefix2 {
            let p = nul(prefix2);
            let ns2 = xmlSearchNs((*style).doc, cur, p.as_ptr());
            if ns2.is_null() {
                let mut m = b"xsl:attribute-set : No namespace found for QName '".to_vec();
                m.extend_from_slice(prefix2);
                m.push(b':');
                m.extend_from_slice(ncname2);
                m.extend_from_slice(b"' in use-attribute-sets\n");
                transform_error(ptr::null_mut(), style, cur, &m);
                (*style).errors += 1;
                return;
            }
            ns_uri2 = (*ns2).href;
        }
        (*set).use_attr_sets = add_use_attr_set_list((*set).use_attr_sets, ncname2, ns_uri2);
    }
}

/// xsltResolveUseAttrSets: merge in the sets `set` names.
unsafe fn resolve_use_attr_sets(
    set: *mut XsltAttrSet,
    top_style: *mut _xsltStylesheet,
    depth: c_int,
) {
    let mut use_ = (*set).use_attr_sets;
    while !use_.is_null() {
        let mut cur = top_style;
        while !cur.is_null() {
            if !(*cur).attributeSets.is_null() {
                let other = xmlHashLookup2((*cur).attributeSets, (*use_).ncname, (*use_).ns)
                    .cast::<XsltAttrSet>();
                if !other.is_null() {
                    resolve_attr_set(other, top_style, cur, (*use_).ncname, (*use_).ns, depth + 1);
                    merge_attr_sets(set, other);
                    break;
                }
            }
            cur = xsltNextImport(cur);
        }
        let next = (*use_).next;
        free_use_attr_set(use_);
        use_ = next;
    }
    (*set).use_attr_sets = ptr::null_mut();
}

/// xsltResolveAttrSet: resolve the references of `set`, then merge in the
/// sets of the same name from the stylesheets `style` imports.
unsafe fn resolve_attr_set(
    set: *mut XsltAttrSet,
    top_style: *mut _xsltStylesheet,
    style: *mut _xsltStylesheet,
    name: *const xmlChar,
    ns: *const xmlChar,
    depth: c_int,
) {
    if (*set).state == ATTRSET_RESOLVED {
        return;
    }
    if (*set).state == ATTRSET_RESOLVING {
        let mut m = b"xsl:attribute-set : use-attribute-sets recursion detected on ".to_vec();
        m.extend_from_slice(cbytes(name));
        m.push(b'\n');
        transform_error(ptr::null_mut(), top_style, ptr::null_mut(), &m);
        (*top_style).errors += 1;
        (*set).state = ATTRSET_RESOLVED;
        return;
    }
    if depth > MAX_RESOLVE_DEPTH {
        let mut m =
            b"xsl:attribute-set : use-attribute-sets maximum recursion depth exceeded on ".to_vec();
        m.extend_from_slice(cbytes(name));
        m.push(b'\n');
        transform_error(ptr::null_mut(), top_style, ptr::null_mut(), &m);
        (*top_style).errors += 1;
        return;
    }
    (*set).state = ATTRSET_RESOLVING;
    resolve_use_attr_sets(set, top_style, depth);
    // Merge imported sets.
    let mut cur = xsltNextImport(style);
    while !cur.is_null() {
        if !(*cur).attributeSets.is_null() {
            let other = xmlHashLookup2((*cur).attributeSets, name, ns).cast::<XsltAttrSet>();
            if !other.is_null() {
                resolve_use_attr_sets(other, top_style, depth);
                merge_attr_sets(set, other);
                xmlHashRemoveEntry2((*cur).attributeSets, name, ns, None);
                free_attr_set(other);
            }
        }
        cur = xsltNextImport(cur);
    }
    (*set).state = ATTRSET_RESOLVED;
}

/// xsltResolveSASCallback.
unsafe extern "C" fn resolve_sas_callback(
    payload: *mut c_void,
    data: *mut c_void,
    name: *const xmlChar,
    ns: *const xmlChar,
    _ignored: *const xmlChar,
) {
    let set = payload.cast::<XsltAttrSet>();
    let asctx = data.cast::<XsltAttrSetContext>();
    let top_style = (*asctx).top_style;
    let style = (*asctx).style;
    if (*asctx).error != 0 {
        if style != top_style {
            free_attr_set(set);
        }
        return;
    }
    resolve_attr_set(set, top_style, style, name, ns, 1);
    // Move the attribute sets to the top stylesheet.
    if style != top_style && xmlHashAddEntry2((*top_style).attributeSets, name, ns, set.cast()) < 0
    {
        let mut m =
            b"xsl:attribute-set : internal error, can't move imported  attribute set ".to_vec();
        m.extend_from_slice(cbytes(name));
        m.push(b'\n');
        generic_error(&m);
        (*asctx).error = 1;
        free_attr_set(set);
    }
}

/// xsltResolveStylesheetAttributeSet: resolve the references between the
/// attribute sets of `style` and its imports, and move every set into
/// `style`'s table.
///
/// # Safety
///
/// `style` is NULL or a valid stylesheet whose import tree is valid.
pub unsafe fn xslt_resolve_stylesheet_attribute_set(style: *mut _xsltStylesheet) {
    if style.is_null() {
        return;
    }
    let mut asctx = XsltAttrSetContext {
        top_style: style,
        style: ptr::null_mut(),
        error: 0,
    };
    let mut cur = style;
    while !cur.is_null() {
        if !(*cur).attributeSets.is_null() {
            if (*style).attributeSets.is_null() {
                (*style).attributeSets = xmlHashCreate(10);
            }
            asctx.style = cur;
            xmlHashScanFull(
                (*cur).attributeSets,
                Some(resolve_sas_callback),
                ptr::addr_of_mut!(asctx).cast(),
            );
            if cur != style {
                // The sets were moved to `style` or freed by the callback.
                xmlHashFree((*cur).attributeSets, None);
                (*cur).attributeSets = ptr::null_mut();
            }
        }
        cur = xsltNextImport(cur);
    }
}

/// xsltAttribute: run the `xsl:attribute` `inst` for `context_node`, with
/// the precomputed data `comp` (made on the spot when `comp` is not
/// `inst`'s).
///
/// # Safety
///
/// `ctxt`, `context_node` and `inst` are NULL or valid; `comp` is NULL or
/// `inst->psvi`.
pub unsafe fn xslt_attribute(
    ctxt: *mut _xsltTransformContext,
    context_node: *mut _xmlNode,
    inst: *mut _xmlNode,
    comp: *mut c_void,
) {
    if ctxt.is_null()
        || context_node.is_null()
        || inst.is_null()
        || (*inst).type_ != XML_ELEMENT_NODE as c_int
    {
        return;
    }
    let mut comp = comp.cast::<XsltAttributeComp>();
    if comp.is_null() || comp != attribute_comp_of(inst) {
        comp = attribute_comp_of(inst);
    }
    let mut temp: *mut XsltAttributeComp = ptr::null_mut();
    if comp.is_null() {
        // Not precomputed (an instruction outside a compiled stylesheet):
        // compute it now, without the compile errors.
        temp = new_attribute_comp(ptr::null_mut(), inst);
        if temp.is_null() {
            transform_error(
                ctxt,
                ptr::null_mut(),
                inst,
                b"Internal error in xsltAttribute(): The XSLT 'attribute' instruction was not compiled.\n",
            );
            return;
        }
        comp = temp;
    }
    attribute_internal(ctxt, context_node, inst, comp);
    if !temp.is_null() {
        free_attribute_comp(temp);
    }
}

unsafe fn attribute_internal(
    ctxt: *mut _xsltTransformContext,
    context_node: *mut _xmlNode,
    inst: *mut _xmlNode,
    comp: *mut XsltAttributeComp,
) {
    // has_name 0: rejected at compile time already.
    if (*comp).has_name == 0 {
        return;
    }
    if (*ctxt).insert.is_null() {
        return;
    }
    let target_elem = (*ctxt).insert;
    if (*target_elem).type_ != XML_ELEMENT_NODE as c_int {
        return;
    }
    if !(*target_elem).children.is_null() {
        transform_error(
            ctxt,
            ptr::null_mut(),
            inst,
            b"xsl:attribute: Cannot add attributes to an element if children have been already added to the element.\n",
        );
        return;
    }

    // The name.
    let qname: Vec<u8> = if (*comp).name.is_null() {
        let prop = eval_attr_value_template(ctxt, inst, b"name\0");
        if prop.is_null() {
            transform_error(
                ctxt,
                ptr::null_mut(),
                inst,
                b"xsl:attribute: The attribute 'name' is missing.\n",
            );
            return;
        }
        let q = cbytes(prop).to_vec();
        if xmlValidateQName(prop, 0) != 0 {
            let mut m = b"xsl:attribute: The effective name '".to_vec();
            m.extend_from_slice(&q);
            m.extend_from_slice(b"' is not a valid QName.\n");
            transform_error(ctxt, ptr::null_mut(), inst, &m);
            // C goes on, to catch further errors.
        }
        xmlFreeImpl(prop.cast());
        if q == b"xmlns" {
            transform_error(
                ctxt,
                ptr::null_mut(),
                inst,
                b"xsl:attribute: The effective name 'xmlns' is not allowed.\n",
            );
            return;
        }
        q
    } else {
        cbytes((*comp).name).to_vec()
    };
    let (prefix0, local) = split_qname(&qname);
    let mut prefix: Option<Vec<u8>> = prefix0.map(<[u8]>::to_vec);
    let name = nul(local);

    // The namespace name.
    let mut ns_name: Option<Vec<u8>> = None;
    if (*comp).has_ns != 0 {
        if !(*comp).ns.is_null() {
            if *(*comp).ns != 0 {
                ns_name = Some(cbytes((*comp).ns).to_vec());
            }
        } else {
            let tmp = eval_attr_value_template(ctxt, inst, b"namespace\0");
            if !tmp.is_null() {
                if *tmp != 0 {
                    ns_name = Some(cbytes(tmp).to_vec());
                }
                xmlFreeImpl(tmp.cast());
            }
        }
        if ns_name.as_deref() == Some(XMLNS_NAMESPACE) {
            transform_error(
                ctxt,
                ptr::null_mut(),
                inst,
                b"xsl:attribute: Namespace http://www.w3.org/2000/xmlns/ forbidden.\n",
            );
            return;
        }
        if ns_name.as_deref() == Some(XML_XML_NAMESPACE) {
            prefix = Some(b"xml".to_vec());
        } else if prefix.as_deref() == Some(b"xml") {
            prefix = None;
        }
    } else if let Some(p) = prefix.as_deref() {
        // Expanded through the declarations in scope of xsl:attribute,
        // not the default one.
        let pc = nul(p);
        let ns = xmlSearchNs((*inst).doc, inst, pc.as_ptr());
        if ns.is_null() {
            let mut m = b"xsl:attribute: The QName '".to_vec();
            m.extend_from_slice(p);
            m.push(b':');
            m.extend_from_slice(local);
            m.extend_from_slice(
                b"' has no namespace binding in scope in the stylesheet; this is an error, \
                  since the namespace was not specified by the instruction itself.\n",
            );
            transform_error(ctxt, ptr::null_mut(), inst, &m);
        } else {
            ns_name = Some(cbytes((*ns).href).to_vec());
        }
    }

    // Find or make a matching declaration in the result tree.
    let mut ns: *mut _xmlNs = ptr::null_mut();
    if let Some(uri) = ns_name.as_deref() {
        let uri_c = nul(uri);
        let pref = match prefix.as_deref() {
            None | Some(b"xmlns") => nul(b"ns_1"),
            Some(p) => nul(p),
        };
        ns = xsltGetSpecialNamespace(ctxt, inst, uri_c.as_ptr(), pref.as_ptr(), target_elem);
        if ns.is_null() {
            let mut m = b"Namespace fixup error: Failed to acquire an in-scope namespace binding \
                          for the generated attribute '{"
                .to_vec();
            m.extend_from_slice(uri);
            m.push(b'}');
            m.extend_from_slice(local);
            m.extend_from_slice(b"'.\n");
            transform_error(ctxt, ptr::null_mut(), inst, &m);
            return;
        }
    }

    // The value.
    let first = (*inst).children;
    if first.is_null() {
        xmlSetNsProp(target_elem, ns, name.as_ptr(), c"".as_ptr().cast());
    } else if (*first).next.is_null()
        && ((*first).type_ == XML_TEXT_NODE as c_int
            || (*first).type_ == XML_CDATA_SECTION_NODE as c_int)
    {
        let content = if (*first).content.is_null() {
            c"".as_ptr().cast()
        } else {
            (*first).content.cast_const()
        };
        xmlSetNsProp(target_elem, ns, name.as_ptr(), content);
    } else {
        // xsltEvalTemplateString(ctxt, contextNode, inst).
        let old_node = (*ctxt).node;
        (*ctxt).node = context_node;
        let value = crate::libxml2::xslt::transform::eval_template_string(ctxt, inst);
        (*ctxt).node = old_node;
        if value.is_null() {
            xmlSetNsProp(target_elem, ns, name.as_ptr(), c"".as_ptr().cast());
        } else {
            xmlSetNsProp(target_elem, ns, name.as_ptr(), value);
            libc::free(value.cast());
        }
    }
}

/// xsltApplyAttributeSet: apply the sets named by `attr_sets`, or, when
/// that is NULL, by the value of the attribute node `inst`.
///
/// # Safety
///
/// `ctxt` is valid; `node` and `inst` are NULL or valid; `attr_sets` is
/// NULL or a NUL-terminated string.
pub unsafe fn xslt_apply_attribute_set(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    inst: *mut _xmlNode,
    attr_sets: *const xmlChar,
) {
    if ctxt.is_null() {
        return;
    }
    let mut attr_sets = attr_sets;
    if attr_sets.is_null() {
        if inst.is_null() {
            return;
        }
        if (*inst).type_ == XML_ATTRIBUTE_NODE as c_int {
            let attr = inst.cast::<_xmlAttr>();
            if !(*attr).children.is_null() {
                attr_sets = (*(*attr).children).content;
            }
        }
        if attr_sets.is_null() {
            return;
        }
    }
    let list = cbytes(attr_sets).to_vec();
    let mut i = 0;
    while i < list.len() {
        while i < list.len() && is_blank(list[i]) {
            i += 1;
        }
        if i >= list.len() {
            break;
        }
        let start = i;
        while i < list.len() && !is_blank(list[i]) {
            i += 1;
        }
        let token = &list[start..i];
        let token_c = nul(token);
        if xmlValidateQName(token_c.as_ptr(), 0) != 0 {
            let mut m = b"The name '".to_vec();
            m.extend_from_slice(token);
            m.extend_from_slice(b"' in use-attribute-sets is not a valid QName.\n");
            transform_error(ctxt, ptr::null_mut(), inst, &m);
            return;
        }
        let (prefix, ncname) = split_qname(token);
        let mut ns_uri: *const xmlChar = ptr::null();
        if let Some(prefix) = prefix {
            let p = nul(prefix);
            let ns = if inst.is_null() {
                ptr::null_mut()
            } else {
                xmlSearchNs((*inst).doc, inst, p.as_ptr())
            };
            if ns.is_null() {
                let mut m = b"use-attribute-set : No namespace found for QName '".to_vec();
                m.extend_from_slice(prefix);
                m.push(b':');
                m.extend_from_slice(ncname);
                m.extend_from_slice(b"'\n");
                transform_error(ctxt, ptr::null_mut(), inst, &m);
                return;
            }
            ns_uri = (*ns).href;
        }
        // Every set was moved to the top stylesheet.
        let style = (*ctxt).style;
        if style.is_null() || (*style).attributeSets.is_null() {
            continue;
        }
        let ncname_c = nul(ncname);
        let set =
            xmlHashLookup2((*style).attributeSets, ncname_c.as_ptr(), ns_uri).cast::<XsltAttrSet>();
        if set.is_null() {
            continue;
        }
        let mut cur = (*set).attrs;
        while !cur.is_null() {
            if !(*cur).attr.is_null() {
                xslt_attribute(ctxt, node, (*cur).attr, (*(*cur).attr).psvi);
            }
            cur = (*cur).next;
        }
    }
}

unsafe extern "C" fn free_attribute_sets_entry(payload: *mut c_void, _name: *mut xmlChar) {
    free_attr_set(payload.cast());
}

/// xsltFreeAttributeSetsHashes.
///
/// # Safety
///
/// `style` is NULL or a valid stylesheet.
pub unsafe fn xslt_free_attribute_sets_hashes(style: *mut _xsltStylesheet) {
    if style.is_null() {
        return;
    }
    if !(*style).attributeSets.is_null() {
        xmlHashFree((*style).attributeSets, Some(free_attribute_sets_entry));
    }
    (*style).attributeSets = ptr::null_mut();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NULL arguments are rejected before anything is dereferenced.
    #[test]
    fn test_null_args() {
        // SAFETY: every function returns on a NULL argument first.
        unsafe {
            xslt_parse_stylesheet_attribute_set(ptr::null_mut(), ptr::null_mut());
            xslt_resolve_stylesheet_attribute_set(ptr::null_mut());
            xslt_free_attribute_sets_hashes(ptr::null_mut());
            xslt_apply_attribute_set(
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            xslt_attribute(
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
        }
    }

    #[test]
    fn test_split_qname() {
        assert_eq!(split_qname(b"a"), (None, &b"a"[..]));
        assert_eq!(split_qname(b"p:a"), (Some(&b"p"[..]), &b"a"[..]));
        assert_eq!(split_qname(b":a"), (None, &b":a"[..]));
    }

    /// What PHP's XSLTProcessor gives for a stylesheet: importStylesheet fails,
    /// transformToXml returns false, or it returns this text (null when empty).
    #[derive(Debug, PartialEq)]
    enum Want {
        Import,
        Fail,
        Out(&'static str),
    }
    use Want::{Fail, Import, Out};

    /// Each stylesheet as PHP's binding runs it: the document parsed with no
    /// options, `xsltParseStylesheetDoc`, `xsltApplyStylesheet` and
    /// `xsltSaveResultToString`.
    ///
    /// # Safety
    ///
    /// Every pointer comes from the call before it and is freed before return.
    unsafe fn run(xsl: &str) -> Want {
        use crate::libxml2::abi::exports_xml2::xmlReadMemory;
        use crate::libxml2::xml::tree::free_doc;
        use crate::libxml2::xslt::{serialization, stylesheet, transform};
        let read = |s: &str| {
            xmlReadMemory(
                s.as_ptr().cast::<c_char>(),
                c_int::try_from(s.len()).unwrap_or(c_int::MAX),
                ptr::null(),
                ptr::null(),
                0,
            )
        };
        let sdoc = read(xsl);
        assert!(!sdoc.is_null(), "the stylesheet is well-formed");
        let style = stylesheet::xsltParseStylesheetDoc(sdoc);
        if style.is_null() {
            free_doc(sdoc);
            return Import;
        }
        let doc = read(r#"<r><i n="1"/><i n="2"/></r>"#);
        let result = transform::xsltApplyStylesheet(style, doc, ptr::null_mut());
        let want = if result.is_null() {
            Fail
        } else {
            let mut txt: *mut xmlChar = ptr::null_mut();
            let mut len: c_int = 0;
            assert_eq!(
                serialization::xsltSaveResultToString(&mut txt, &mut len, result, style),
                0
            );
            let out = if txt.is_null() {
                String::new()
            } else {
                let bytes = core::slice::from_raw_parts(txt, usize::try_from(len).unwrap_or(0));
                let s = String::from_utf8_lossy(bytes).into_owned();
                libc::free(txt.cast::<c_void>());
                s
            };
            free_doc(result);
            Out(Box::leak(out.into_boxed_str()))
        };
        free_doc(doc);
        stylesheet::xsltFreeStylesheet(style);
        want
    }

    /// Attribute sets and `xsl:attribute`: use-attribute-sets on literal result
    /// elements, `xsl:element` and `xsl:copy`, merging, recursion, namespaces,
    /// AVT names and the compile-time and run-time errors, against php8.5
    /// (libxslt 1.1.39, libxml2 2.9.14).
    #[test]
    fn test_attribute_sets_match_php85() {
        #[rustfmt::skip]
        let cases: &[(&str, &str, Want)] = &[
        ("basic", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute name=\"a\">1</xsl:attribute><xsl:attribute name=\"b\">2</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"s\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" a=\"1\" b=\"2\"/>\n")),
        ("ns-prefix", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"p:s\"><xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"q:s\"/><o2 xsl:use-attribute-sets=\"p:s\"/><o3 xsl:use-attribute-sets=\"s\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" a=\"1\"/><o2 xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" a=\"1\"/><o3 xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"/>\n")),
        ("ns-vs-none", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute name=\"a\">none</xsl:attribute></xsl:attribute-set><xsl:attribute-set name=\"p:s\"><xsl:attribute name=\"a\">p</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"s\"/><o2 xsl:use-attribute-sets=\"q:s\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" a=\"none\"/><o2 xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" a=\"p\"/>\n")),
        ("uses", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"a\" use-attribute-sets=\"b c\"><xsl:attribute name=\"x\">a</xsl:attribute></xsl:attribute-set><xsl:attribute-set name=\"b\"><xsl:attribute name=\"x\">b</xsl:attribute><xsl:attribute name=\"y\">b</xsl:attribute></xsl:attribute-set><xsl:attribute-set name=\"c\"><xsl:attribute name=\"z\">c</xsl:attribute><xsl:attribute name=\"y\">c</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"a\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" x=\"a\" y=\"b\" z=\"c\"/>\n")),
        ("redefine", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:attribute-set name=\"s\"><xsl:attribute name=\"b\">2</xsl:attribute><xsl:attribute name=\"a\">3</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"s\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" a=\"3\" b=\"2\"/>\n")),
        ("self-recursion", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\" use-attribute-sets=\"s\"><xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"s\"/></xsl:template></xsl:stylesheet>", Import),
        ("undefined", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"nosuch\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"/>\n")),
        ("bad-qname", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"1a\"><xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o/></xsl:template></xsl:stylesheet>", Import),
        ("unbound-set", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"zz:s\"><xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o/></xsl:template></xsl:stylesheet>", Import),
        ("unbound-use", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"zz:s\"/></xsl:template></xsl:stylesheet>", Fail),
        ("bad-use-qname", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"1x\"/></xsl:template></xsl:stylesheet>", Fail),
        ("bad-use-in-set", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\" use-attribute-sets=\"1x\"><xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o/></xsl:template></xsl:stylesheet>", Import),
        ("unbound-use-in-set", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\" use-attribute-sets=\"zz:x\"><xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o/></xsl:template></xsl:stylesheet>", Import),
        ("children", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:text>t</xsl:text><foo/>x<xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"s\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" a=\"1\"/>\n")),
        ("no-name", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set><xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"/>\n")),
        ("element-copy", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute name=\"a\"><xsl:value-of select=\"@n\"/></xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><xsl:for-each select=\"r/i\"><xsl:element name=\"e\" use-attribute-sets=\"s\"/><xsl:copy use-attribute-sets=\"s\"/></xsl:for-each></xsl:template></xsl:stylesheet>", Out("<e a=\"1\"/><i a=\"1\"/><e a=\"2\"/><i a=\"2\"/>\n")),
        ("order", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"a\"><xsl:attribute name=\"x\">a</xsl:attribute></xsl:attribute-set><xsl:attribute-set name=\"b\"><xsl:attribute name=\"x\">b</xsl:attribute><xsl:attribute name=\"y\">b</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\" b  a \" x=\"lre\"/><o2 xsl:use-attribute-sets=\"a b\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" x=\"lre\" y=\"b\"/><o2 xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" x=\"b\" y=\"b\"/>\n")),
        ("avt-names", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"a\" use-attribute-sets=\"b\"><xsl:attribute name=\"{'x'}\">a</xsl:attribute></xsl:attribute-set><xsl:attribute-set name=\"b\"><xsl:attribute name=\"{'y'}\">b</xsl:attribute><xsl:attribute name=\"w\">b</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"a\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" x=\"a\" w=\"b\"/>\n")),
        ("ns-attr", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute name=\"p:a\">1</xsl:attribute><xsl:attribute name=\"a\" namespace=\"urn:o\">2</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"s\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" xmlns:ns_1=\"urn:o\" p:a=\"1\" ns_1:a=\"2\"/>\n")),
        ("dup-uses", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"a\" use-attribute-sets=\"b b\"><xsl:attribute name=\"x\">a</xsl:attribute></xsl:attribute-set><xsl:attribute-set name=\"b\"><xsl:attribute name=\"y\">b</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"a\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" x=\"a\" y=\"b\"/>\n")),
        ("chain", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"a\" use-attribute-sets=\"b\"><xsl:attribute name=\"x\">a</xsl:attribute></xsl:attribute-set><xsl:attribute-set name=\"b\" use-attribute-sets=\"c\"><xsl:attribute name=\"y\">b</xsl:attribute></xsl:attribute-set><xsl:attribute-set name=\"c\"><xsl:attribute name=\"z\">c</xsl:attribute><xsl:attribute name=\"x\">c</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"a\"/><o2 xsl:use-attribute-sets=\"c b\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" x=\"a\" y=\"b\" z=\"c\"/><o2 xmlns:p=\"urn:p\" xmlns:q=\"urn:p\" xmlns:o=\"urn:o\" z=\"c\" x=\"c\" y=\"b\"/>\n")),
        ("prefixed", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"p:a\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" p:a=\"1\"/>\n")),
        ("ns-noprefix", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"a\" namespace=\"urn:x\">1</xsl:attribute><xsl:attribute name=\"b\" namespace=\"urn:y\">2</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xmlns:ns_1=\"urn:x\" xmlns:ns_1_1=\"urn:y\" ns_1:a=\"1\" ns_1_1:b=\"2\"/>\n")),
        ("ns-prefix-other", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"p:a\" namespace=\"urn:other\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:other\" p:a=\"1\"/>\n")),
        ("ns-empty", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"p:a\" namespace=\"\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o a=\"1\"/>\n")),
        ("ns-avt", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"a\" namespace=\"{concat('urn:','z')}\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xmlns:ns_1=\"urn:z\" ns_1:a=\"1\"/>\n")),
        ("ns-avt-empty", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"p:a\" namespace=\"{''}\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o a=\"1\"/>\n")),
        ("ns-xmlns", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"a\" namespace=\"http://www.w3.org/2000/xmlns/\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Fail),
        ("ns-xml", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"lang\" namespace=\"http://www.w3.org/XML/1998/namespace\">en</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xml:lang=\"en\"/>\n")),
        ("xml-prefix", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"xml:lang\">en</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xml:lang=\"en\"/>\n")),
        ("xml-prefix-other-ns", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"xml:a\" namespace=\"urn:q\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xmlns:ns_1=\"urn:q\" ns_1:a=\"1\"/>\n")),
        ("xmlns-prefix-ns", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"xmlns:a\" namespace=\"urn:q\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xmlns:ns_1=\"urn:q\" ns_1:a=\"1\"/>\n")),
        ("avt-name", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"{concat('a','b')}\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o ab=\"1\"/>\n")),
        ("avt-name-prefixed", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"{'p:z'}\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" p:z=\"1\"/>\n")),
        ("avt-name-unbound", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"{'zz:z'}\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Fail),
        ("avt-bad", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"{'1x'}\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Fail),
        ("avt-xmlns", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"{'xmlns'}\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Fail),
        ("bad-name", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"1x\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Import),
        ("xmlns-name", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"xmlns\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Import),
        ("unbound", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"zz:a\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Import),
        ("no-name", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute>1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Import),
        ("after-child", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><c/><xsl:attribute name=\"a\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Fail),
        ("after-text", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o>t<xsl:attribute name=\"a\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Fail),
        ("top-level", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:attribute name=\"a\">1</xsl:attribute><o/></xsl:template></xsl:stylesheet>", Out("<o/>\n")),
        ("dup", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"a\">1</xsl:attribute><xsl:attribute name=\"b\">2</xsl:attribute><xsl:attribute name=\"a\">3</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o a=\"3\" b=\"2\"/>\n")),
        ("empty", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"a\"/></o></xsl:template></xsl:stylesheet>", Out("<o a=\"\"/>\n")),
        ("elem-content", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"a\"><b>x</b>y<xsl:comment>c</xsl:comment><xsl:value-of select=\"count(//i)\"/></xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o a=\"xy2\"/>\n")),
        ("text-entity", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"a\">&lt;&amp;\"</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o a=\"&lt;&amp;&quot;\"/>\n")),
        ("doe", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"a\"><xsl:text disable-output-escaping=\"yes\">&lt;</xsl:text></xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o a=\"&lt;\"/>\n")),
        ("cdata", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"a\"><![CDATA[<x>]]></xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o a=\"&lt;x&gt;\"/>\n")),
        ("in-element", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:element name=\"e\"><xsl:attribute name=\"a\">1</xsl:attribute><xsl:attribute name=\"p:b\">2</xsl:attribute></xsl:element></xsl:template></xsl:stylesheet>", Out("<e xmlns:p=\"urn:p\" a=\"1\" p:b=\"2\"/>\n")),
        ("in-copy", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:for-each select=\"r/i\"><xsl:copy><xsl:attribute name=\"a\"><xsl:value-of select=\"@n\"/></xsl:attribute></xsl:copy></xsl:for-each></xsl:template></xsl:stylesheet>", Out("<i a=\"1\"/><i a=\"2\"/>\n")),
        ("in-rtf", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:variable name=\"v\"><e><xsl:attribute name=\"a\">1</xsl:attribute></e></xsl:variable><o><xsl:copy-of select=\"$v\"/></o></xsl:template></xsl:stylesheet>", Out("<o><e a=\"1\"/></o>\n")),
        ("replace-lre", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o a=\"lre\"><xsl:attribute name=\"a\">new</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o a=\"new\"/>\n")),
        ("id", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:attribute name=\"xml:id\">i1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xml:id=\"i1\"/>\n")),
        ("ns-default-in-scope", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o xmlns=\"urn:d\"><xsl:attribute name=\"a\" namespace=\"urn:d\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xmlns=\"urn:d\" xmlns:ns_1=\"urn:d\" ns_1:a=\"1\"/>\n")),
        ("ns-reuse", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o xmlns:k=\"urn:k\"><xsl:attribute name=\"a\" namespace=\"urn:k\">1</xsl:attribute><xsl:attribute name=\"k:b\">2</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xmlns:k=\"urn:k\" xmlns:ns_1=\"urn:k\" ns_1:a=\"1\" k:b=\"2\"/>\n")),
        ("ns-prefix-clash", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o xmlns:k=\"urn:k\"><xsl:attribute name=\"k:a\" namespace=\"urn:other\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xmlns:k=\"urn:k\" xmlns:k_1=\"urn:other\" k_1:a=\"1\"/>\n")),
        ("ns1-taken", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\" exclude-result-prefixes=\"p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o xmlns:ns_1=\"urn:t\"><xsl:attribute name=\"a\" namespace=\"urn:x\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xmlns:ns_1=\"urn:t\" xmlns:ns_1_1=\"urn:x\" ns_1_1:a=\"1\"/>\n")),
        ("element-xmlns-prefix", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:element name=\"xmlns:e\" namespace=\"urn:x\"/></xsl:template></xsl:stylesheet>", Out("")),
        ("lines", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/>\n<xsl:template match=\"/\">\n<o\n xsl:use-attribute-sets=\"zz:q\"/>\n</xsl:template>\n</xsl:stylesheet>", Fail),
        ("lines-attr", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/>\n<xsl:template match=\"/\">\n<o>\n<c/>\n<xsl:attribute\n name=\"a\">1</xsl:attribute></o>\n</xsl:template>\n</xsl:stylesheet>", Fail),
        ("element-avt", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><xsl:element name=\"e\" use-attribute-sets=\"{concat('','s')}\"/></xsl:template></xsl:stylesheet>", Out("<e a=\"1\"/>\n")),
        ("copy-doc", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><xsl:copy use-attribute-sets=\"s\"><o/></xsl:copy></xsl:template></xsl:stylesheet>", Out("<o/>\n")),
        ("blank-list", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:attribute-set name=\"t\"><xsl:attribute name=\"b\">2</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"&#9;s&#10; &#13;t \"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" a=\"1\" b=\"2\"/>\n")),
        ("set-attr-no-name", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute>1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o/></xsl:template></xsl:stylesheet>", Import),
        ("set-bad-select", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute name=\"a\"><xsl:value-of select=\"+++\"/></xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o/></xsl:template></xsl:stylesheet>", Import),
        ("rejected-set-content", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"1x\"><xsl:attribute name=\"2y\"><xsl:value-of select=\"+++\"/></xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o/></xsl:template></xsl:stylesheet>", Import),
        ("error-order", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:for-each select=\"+++\"><xsl:value-of select=\"][\"/></xsl:for-each></xsl:template></xsl:stylesheet>", Import),
        ("context", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute name=\"n\"><xsl:value-of select=\"@n\"/></xsl:attribute><xsl:attribute name=\"{concat('k', @n)}\">x</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><xsl:for-each select=\"r/i\"><o xsl:use-attribute-sets=\"s\"/></xsl:for-each></xsl:template></xsl:stylesheet>", Out("<o n=\"1\" k1=\"x\"/><o n=\"2\" k2=\"x\"/>\n")),
        ("set-ns-avt", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute name=\"a\" namespace=\"{concat('urn:', 'k')}\">1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><o xsl:use-attribute-sets=\"s\"/></xsl:template></xsl:stylesheet>", Out("<o xmlns:p=\"urn:p\" xmlns:ns_1=\"urn:k\" ns_1:a=\"1\"/>\n")),
        ("undeclare-default", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o xmlns=\"urn:d\"><xsl:element name=\"x\" namespace=\"\"/></o></xsl:template></xsl:stylesheet>", Out("<o xmlns=\"urn:d\" xmlns:p=\"urn:p\"><x xmlns=\"\"/></o>\n")),
        ("long-prefix", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o xmlns:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa=\"urn:t\"><xsl:attribute name=\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa:b\" namespace=\"urn:other\">1</xsl:attribute></o></xsl:template></xsl:stylesheet>", Out("<o xmlns:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa=\"urn:t\" xmlns:p=\"urn:p\" xmlns:aaaaaaaaaaaaaaaaaaaaaaaaaaaaa=\"urn:other\" aaaaaaaaaaaaaaaaaaaaaaaaaaaaa:b=\"1\"/>\n")),
        ("attr-in-attr-set-copy", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:attribute-set name=\"s\"><xsl:attribute name=\"a\">1</xsl:attribute></xsl:attribute-set><xsl:template match=\"/\"><xsl:for-each select=\"r/i\"><xsl:copy use-attribute-sets=\"s\"><xsl:attribute name=\"b\">2</xsl:attribute></xsl:copy></xsl:for-each></xsl:template></xsl:stylesheet>", Out("<i a=\"1\" b=\"2\"/><i a=\"1\" b=\"2\"/>\n")),
        ];
        let mut wrong = Vec::new();
        for (name, xsl, want) in cases {
            // SAFETY: `run` owns everything it allocates.
            let got = unsafe { run(xsl) };
            if &got != want {
                wrong.push(format!("{name}: want {want:?}, got {got:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
