// Derived from libxslt 1.1.39 variables.c and transform.c. Similarity metric to original: 23%
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! The variables of a transformation as libxslt 1.1.39 keeps them.
//!
//! - Local variables and parameters live on the context's stack
//!   (`varsTab`, `varsNr`), and a template sees only the part above
//!   `varsBase`, which xsltApplyXSLTTemplate moves up on entry: a called
//!   template does not see its caller's locals.
//! - A sequence constructor pops the variables it declared when it ends
//!   (xsltLocalVariablePop), so a variable is not visible past its
//!   parent.
//! - Global variables and parameters are in a pool, a 2.9.14 hash table
//!   keyed by (local name, namespace URI): the caller's parameters first,
//!   then the stylesheets' declarations, which are evaluated in the
//!   table's order and on demand when one refers to another
//!   (xsltEvalGlobalVariables, xsltEvalGlobalVariable), with the computing
//!   marker detecting a recursive definition.
//! - Names are expanded names: a `$p:v` is the variable whose URI is the
//!   one `p` is bound to, whatever prefix its declaration used.

use core::ffi::{c_int, c_void, CStr};
use core::ptr;
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::raw::c_char;

use super::{xsltFreeStackElem, XSLT_VAR_INTERNAL, XSLT_VAR_PARAM};
use crate::libxml2::abi::exports_xml2::{object_to_xpathvalue_pub, xmlXPathNewCString};
use crate::libxml2::abi::structs::{
    _xmlDoc, _xmlNode, _xmlXPathObject, _xsltStackElem, _xsltStylesheet, _xsltTransformContext,
};
use crate::libxml2::abi::types::{xmlChar, xmlElementType, xmlXPathObjectType};
use crate::libxml2::xml::hash::{self, HashTable};
use crate::libxml2::xml::xpath::types::XPathValue;
use crate::libxml2::xslt::errors::transform_error_msg;
use crate::libxml2::xslt::stylesheet::{mark_table, CTable};
use crate::libxml2::xslt::transform::{
    XSLT_COMP_TYPE_PARAM, XSLT_COMP_TYPE_WITHPARAM, XSLT_STATE_STOPPED,
};

/// `xsltComputingGlobalVarMarker`: the name a global has while its value
/// is computed, which is how a reference back to it is found to be
/// recursive (and what "Evaluating global variable %s failed" prints).
const COMPUTING: &CStr = c" var/param being computed";

/// The scope level of an `xsl:with-param` on the stack: below every level
/// a sequence constructor pops, and not freed by the stack (the
/// instruction that evaluated it frees it).
pub(crate) const WITH_PARAM_LEVEL: c_int = -1;

/// The bytes of a C string, or None for NULL.
///
/// # Safety
///
/// `s` is NULL or a NUL-terminated string that outlives the result.
unsafe fn bytes<'a>(s: *const xmlChar) -> Option<&'a [u8]> {
    (!s.is_null()).then(|| CStr::from_ptr(s.cast::<c_char>()).to_bytes())
}

/// A `malloc` copy of `b`, NUL-terminated, which xsltFreeStackElem frees
/// for an element flagged XSLT_VAR_INTERNAL.
pub(crate) fn dup(b: &[u8]) -> *mut xmlChar {
    // SAFETY: the buffer is len + 1 bytes, filled before it is returned.
    unsafe {
        let p = libc::malloc(b.len() + 1).cast::<u8>();
        if !p.is_null() {
            ptr::copy_nonoverlapping(b.as_ptr(), p, b.len());
            *p.add(b.len()) = 0;
        }
        p
    }
}

/// The expanded name of the QName `qname` used on `node`
/// (xsltGetQNameURI): the local part and the URI its prefix is bound to
/// there, `xml` being always bound. A prefix bound to nothing leaves the
/// name without a namespace.
///
/// # Safety
///
/// `node` is NULL or a live node.
pub(crate) unsafe fn expanded_name(
    node: *mut _xmlNode,
    qname: &[u8],
) -> (Vec<u8>, Option<Vec<u8>>) {
    let Some(colon) = qname.iter().position(|&b| b == b':') else {
        return (qname.to_vec(), None);
    };
    if colon == 0 {
        return (qname.to_vec(), None);
    }
    let (prefix, local) = (&qname[..colon], &qname[colon + 1..]);
    if prefix == b"xml" {
        return (
            local.to_vec(),
            Some(b"http://www.w3.org/XML/1998/namespace".to_vec()),
        );
    }
    if node.is_null() {
        return (local.to_vec(), None);
    }
    let pfx = dup(prefix);
    if pfx.is_null() {
        return (local.to_vec(), None);
    }
    let ns = crate::libxml2::xml::tree::search_ns((*node).doc, node, pfx);
    libc::free(pfx.cast::<c_void>());
    let uri = if ns.is_null() {
        None
    } else {
        bytes((*ns).href).map(<[u8]>::to_vec)
    };
    (local.to_vec(), uri)
}

/// Names an element of the stack or pool with the expanded name given.
///
/// # Safety
///
/// `elem` is a live stack element.
unsafe fn is_named(elem: *const _xsltStackElem, name: &[u8], uri: Option<&[u8]>) -> bool {
    bytes((*elem).name) == Some(name) && bytes((*elem).nameURI) == uri
}

// ── The local stack (transform.c) ───────────────────────────────────────

/// `xsltLocalVariablePush`: put `var` on top of the stack at `level`.
///
/// # Safety
///
/// `ctxt` is a live transformation; `var` a live stack element, owned by
/// the stack when `level` is 0 or more.
pub(crate) unsafe fn local_variable_push(
    ctxt: *mut _xsltTransformContext,
    var: *mut _xsltStackElem,
    level: c_int,
) -> c_int {
    let c = &mut *ctxt;
    if c.varsNr >= c.varsMax {
        let new_max = if c.varsMax == 0 { 10 } else { 2 * c.varsMax };
        let tab = libc::realloc(
            c.varsTab.cast::<c_void>(),
            usize::try_from(new_max).unwrap_or(0) * core::mem::size_of::<*mut _xsltStackElem>(),
        )
        .cast::<*mut _xsltStackElem>();
        if tab.is_null() {
            return -1;
        }
        c.varsTab = tab;
        c.varsMax = new_max;
    }
    *c.varsTab.add(usize::try_from(c.varsNr).unwrap_or(0)) = var;
    c.varsNr += 1;
    c.vars = var;
    (*var).level = level;
    0
}

/// Point `ctxt->vars` at the top of the stack.
///
/// # Safety
///
/// `ctxt` is a live transformation.
unsafe fn reset_top(ctxt: *mut _xsltTransformContext) {
    let c = &mut *ctxt;
    c.vars = if c.varsNr > 0 {
        *c.varsTab.add(usize::try_from(c.varsNr - 1).unwrap_or(0))
    } else {
        ptr::null_mut()
    };
}

/// `xsltLocalVariablePop`: take off the stack, down to `limit_nr`
/// entries, the variables above `level`, freeing those the stack owns.
///
/// # Safety
///
/// `ctxt` is a live transformation.
pub(crate) unsafe fn local_variable_pop(
    ctxt: *mut _xsltTransformContext,
    limit_nr: c_int,
    level: c_int,
) {
    let c = &mut *ctxt;
    while c.varsNr > 0 && c.varsNr > limit_nr {
        let var = *c.varsTab.add(usize::try_from(c.varsNr - 1).unwrap_or(0));
        if (*var).level <= level {
            break;
        }
        if (*var).level >= 0 {
            xsltFreeStackElem(var);
        }
        c.varsNr -= 1;
    }
    reset_top(ctxt);
}

/// `xsltTemplateParamsCleanup`: take a template's parameters and
/// variables off the stack, down to `varsBase`; the caller's
/// `xsl:with-param` elements are left to it.
///
/// # Safety
///
/// `ctxt` is a live transformation.
pub(crate) unsafe fn template_params_cleanup(ctxt: *mut _xsltTransformContext) {
    let c = &mut *ctxt;
    while c.varsNr > c.varsBase {
        let var = *c.varsTab.add(usize::try_from(c.varsNr - 1).unwrap_or(0));
        if (*var).level >= 0 {
            xsltFreeStackElem(var);
        }
        c.varsNr -= 1;
    }
    reset_top(ctxt);
}

/// `xsltStackLookup`: the variable of that name in the current template's
/// part of the stack, the most recent first.
///
/// # Safety
///
/// `ctxt` is a live transformation.
unsafe fn stack_lookup(
    ctxt: *mut _xsltTransformContext,
    name: &[u8],
    uri: Option<&[u8]>,
) -> *mut _xsltStackElem {
    let c = &*ctxt;
    let mut i = c.varsNr;
    while i > c.varsBase && i > 0 {
        let cur = *c.varsTab.add(usize::try_from(i - 1).unwrap_or(0));
        if !cur.is_null() && is_named(cur, name, uri) {
            return cur;
        }
        i -= 1;
    }
    ptr::null_mut()
}

/// `xsltCheckStackElem`: 0 when no variable of that name is in scope,
/// 1 for a variable, 2 for a parameter, 3 for a caller's parameter.
///
/// # Safety
///
/// `ctxt` is a live transformation.
pub(crate) unsafe fn check_stack_elem(
    ctxt: *mut _xsltTransformContext,
    name: &[u8],
    uri: Option<&[u8]>,
) -> c_int {
    let cur = stack_lookup(ctxt, name, uri);
    if cur.is_null() {
        return 0;
    }
    let comp = (*cur).comp.cast_const().cast::<c_int>();
    if ptr::eq(comp, &raw const XSLT_COMP_TYPE_WITHPARAM) {
        3
    } else if ptr::eq(comp, &raw const XSLT_COMP_TYPE_PARAM) {
        2
    } else {
        1
    }
}

// ── The global pool (variables.c) ───────────────────────────────────────

/// One transformation's global variables and parameters.
struct Pool {
    /// `ctxt->globalVars`: the elements by (name, URI).
    table: *mut HashTable,
    /// The elements, which the pool owns.
    owned: Vec<*mut _xsltStackElem>,
    /// The declaring element of each stylesheet global (`comp->inst`).
    insts: HashMap<usize, usize>,
}

thread_local! {
    /// The pool of each transformation, by its address.
    static POOLS: RefCell<HashMap<usize, Pool>> = RefCell::new(HashMap::new());
}

/// The pool's table, made as C makes `ctxt->globalVars` (xmlHashCreate(20),
/// which draws its seed) the first time it is wanted.
fn pool_table(ctxt: *mut _xsltTransformContext) -> *mut HashTable {
    POOLS.with(|p| {
        let mut p = p.borrow_mut();
        let pool = p.entry(ctxt as usize).or_insert_with(|| {
            mark_table(ctxt as *const c_void, CTable::GlobalVars);
            Pool {
                table: hash::hash_create(20),
                owned: Vec::new(),
                insts: HashMap::new(),
            }
        });
        pool.table
    })
}

/// Make the pool of `ctxt` where C makes its `globalVars` table.
pub(crate) fn ensure_global_pool(ctxt: *mut _xsltTransformContext) {
    let _ = pool_table(ctxt);
}

/// The element of the pool with that name.
///
/// # Safety
///
/// `ctxt` is a live transformation.
unsafe fn pool_lookup(
    ctxt: *mut _xsltTransformContext,
    name: &[u8],
    uri: Option<&[u8]>,
) -> *mut _xsltStackElem {
    let table = pool_table(ctxt);
    let n = dup(name);
    let u = uri.map_or(ptr::null_mut(), dup);
    let found = hash::hash_lookup2(table, n, u).cast::<_xsltStackElem>();
    libc::free(n.cast::<c_void>());
    if !u.is_null() {
        libc::free(u.cast::<c_void>());
    }
    found
}

/// Add `elem` to the pool; false when one of that name is there already.
///
/// # Safety
///
/// `ctxt` is a live transformation; `elem` a live element, which the pool
/// owns from now on if it is added.
unsafe fn pool_add(
    ctxt: *mut _xsltTransformContext,
    elem: *mut _xsltStackElem,
    inst: *mut _xmlNode,
) -> bool {
    let table = pool_table(ctxt);
    if hash::hash_add_entry2(table, (*elem).name, (*elem).nameURI, elem.cast::<c_void>()) != 0 {
        return false;
    }
    POOLS.with(|p| {
        if let Some(pool) = p.borrow_mut().get_mut(&(ctxt as usize)) {
            pool.owned.push(elem);
            if !inst.is_null() {
                pool.insts.insert(elem as usize, inst as usize);
            }
        }
    });
    true
}

/// The declaring element of a global of the pool.
fn pool_inst(ctxt: *mut _xsltTransformContext, elem: *mut _xsltStackElem) -> *mut _xmlNode {
    POOLS.with(|p| {
        p.borrow()
            .get(&(ctxt as usize))
            .and_then(|pool| pool.insts.get(&(elem as usize)).copied())
            .map_or(ptr::null_mut(), |i| i as *mut _xmlNode)
    })
}

/// Free the pool of `ctxt` (xsltFreeTransformContext freeing globalVars).
///
/// # Safety
///
/// `ctxt` is a transformation being freed; nothing refers to its globals.
pub(crate) unsafe fn free_global_pool(ctxt: *mut _xsltTransformContext) {
    let pool = POOLS.with(|p| p.borrow_mut().remove(&(ctxt as usize)));
    if let Some(pool) = pool {
        hash::hash_free(pool.table, None);
        for elem in pool.owned {
            xsltFreeStackElem(elem);
        }
    }
}

/// A new element the pool or stack owns, with copies of the strings.
fn new_elem(name: &[u8], uri: Option<&[u8]>, select: Option<&[u8]>) -> *mut _xsltStackElem {
    // SAFETY: a zeroed element, its strings malloc'd and freed by
    // xsltFreeStackElem through XSLT_VAR_INTERNAL.
    unsafe {
        let elem = libc::calloc(1, core::mem::size_of::<_xsltStackElem>()).cast::<_xsltStackElem>();
        if elem.is_null() {
            return elem;
        }
        (*elem).name = dup(name);
        (*elem).nameURI = uri.map_or(ptr::null(), |u| dup(u).cast_const());
        (*elem).select = select.map_or(ptr::null(), |s| dup(s).cast_const());
        (*elem).flags = XSLT_VAR_INTERNAL;
        elem
    }
}

/// An XPath expression evaluated as a top-level one is (XSLT 1.0 §11.4):
/// on the root node of the source document, alone in its list, with the
/// namespaces in scope at `inst` (none for a caller's parameter).
///
/// # Safety
///
/// `ctxt` is a live transformation; `inst` NULL or a live node.
unsafe fn eval_top_level(
    ctxt: *mut _xsltTransformContext,
    select: *const xmlChar,
    inst: *mut _xmlNode,
) -> *mut _xmlXPathObject {
    let xp = (*ctxt).xpathCtxt;
    if xp.is_null() || select.is_null() {
        return ptr::null_mut();
    }
    let root = (*ctxt).initialContextNode;
    let doc = (*ctxt).initialContextDoc;
    let saved = (
        (*xp).node,
        (*xp).doc,
        (*xp).contextSize,
        (*xp).proximityPosition,
    );
    (*xp).node = root;
    (*xp).doc = doc;
    (*xp).contextSize = 1;
    (*xp).proximityPosition = 1;
    let internal = (*xp)
        .extra
        .cast::<crate::libxml2::xml::xpath::context::XPathContext>();
    let saved_internal = if internal.is_null() {
        None
    } else {
        let i = &mut *internal;
        let s = (
            i.context_node,
            i.document,
            i.context_size,
            i.context_position,
            i.proximity_position,
        );
        i.context_node = root;
        i.document = doc;
        i.context_size = 1;
        i.context_position = 1;
        i.proximity_position = 1;
        Some(s)
    };
    let saved_inst = (*ctxt).inst;
    (*ctxt).inst = inst;
    let obj = crate::libxml2::xslt::transform::with_in_scope_ns(ctxt, inst, || {
        crate::libxml2::abi::exports_xml2::xslt_eval_expression(select, xp)
    });
    (*ctxt).inst = saved_inst;
    (*xp).node = saved.0;
    (*xp).doc = saved.1;
    (*xp).contextSize = saved.2;
    (*xp).proximityPosition = saved.3;
    if let Some(s) = saved_internal {
        let i = &mut *internal;
        i.context_node = s.0;
        i.document = s.1;
        i.context_size = s.2;
        i.context_position = s.3;
        i.proximity_position = s.4;
    }
    obj
}

/// A result tree fragment of the content `tree`, instantiated for the
/// current node into a document the transformation keeps
/// (xsltRegisterPersistRVT), as the value of a global.
///
/// # Safety
///
/// `ctxt` is a live transformation; `tree` a live node list.
unsafe fn global_fragment(
    ctxt: *mut _xsltTransformContext,
    tree: *mut _xmlNode,
) -> *mut _xmlXPathObject {
    let doc = crate::libxml2::xml::tree::new_doc(ptr::null());
    if doc.is_null() {
        return ptr::null_mut();
    }
    let saved_insert = (*ctxt).insert;
    let saved_output = (*ctxt).output;
    let xp = (*ctxt).xpathCtxt;
    let saved_doc = if xp.is_null() {
        ptr::null_mut()
    } else {
        (*xp).doc
    };
    if !xp.is_null() {
        (*xp).doc = (*ctxt).initialContextDoc;
    }
    (*ctxt).insert = doc.cast::<_xmlNode>();
    (*ctxt).output = doc;
    crate::libxml2::xslt::transform::execute_content(ctxt, tree);
    (*ctxt).insert = saved_insert;
    (*ctxt).output = saved_output;
    if !xp.is_null() {
        (*xp).doc = saved_doc;
    }
    crate::libxml2::xslt::documents::xsltRegisterRVT(ctxt, doc);
    fragment_object(doc)
}

/// The object a result tree fragment is held in here: an
/// `XPATH_XSLT_TREE` whose `nodesetval` is the fragment's document, as
/// object_to_xpathvalue reads it.
pub(crate) fn fragment_object(doc: *mut _xmlDoc) -> *mut _xmlXPathObject {
    // SAFETY: a zeroed object; xmlXPathFreeObject frees only the object.
    unsafe {
        let obj =
            libc::calloc(1, core::mem::size_of::<_xmlXPathObject>()).cast::<_xmlXPathObject>();
        if !obj.is_null() {
            (*obj).type_ = xmlXPathObjectType::XPATH_XSLT_TREE as c_int;
            (*obj).nodesetval = doc.cast::<c_void>();
        }
        obj
    }
}

/// `xsltEvalGlobalVariable`: the value of a global, computed the first
/// time, under the computing marker.
///
/// # Safety
///
/// `ctxt` is a live transformation; `elem` an element of its pool.
unsafe fn eval_global_variable(
    elem: *mut _xsltStackElem,
    ctxt: *mut _xsltTransformContext,
) -> *mut _xmlXPathObject {
    if (*elem).computed != 0 {
        return (*elem).value;
    }
    let inst = pool_inst(ctxt, elem);
    let old_inst = (*ctxt).inst;
    let old_name = (*elem).name;
    (*elem).name = COMPUTING.as_ptr().cast::<xmlChar>();
    let result = if !(*elem).select.is_null() {
        let result = eval_top_level(ctxt, (*elem).select, inst);
        if result.is_null() {
            let mut m = b"Evaluating global variable ".to_vec();
            m.extend_from_slice(COMPUTING.to_bytes());
            m.extend_from_slice(b" failed\n");
            transform_error_msg(ctxt, ptr::null_mut(), inst, &m);
            (*ctxt).state = XSLT_STATE_STOPPED;
        }
        result
    } else if (*elem).tree.is_null() {
        xmlXPathNewCString(c"".as_ptr().cast::<xmlChar>())
    } else {
        global_fragment(ctxt, (*elem).tree)
    };
    (*elem).name = old_name;
    (*ctxt).inst = old_inst;
    if !result.is_null() {
        (*elem).value = result;
        (*elem).computed = 1;
    }
    result
}

/// `xsltGlobalVariableLookup`: the value of the global of that name,
/// computed if it was not; NULL when there is none, or it is being
/// computed ("Recursive definition"), or it failed.
///
/// # Safety
///
/// `ctxt` is a live transformation.
unsafe fn global_variable_lookup(
    ctxt: *mut _xsltTransformContext,
    name: &[u8],
    uri: Option<&[u8]>,
) -> *mut _xmlXPathObject {
    if (*ctxt).xpathCtxt.is_null() {
        return ptr::null_mut();
    }
    let elem = pool_lookup(ctxt, name, uri);
    if elem.is_null() {
        return ptr::null_mut();
    }
    if (*elem).computed == 0 {
        if ptr::eq((*elem).name, COMPUTING.as_ptr().cast::<xmlChar>()) {
            let mut m = b"Recursive definition of ".to_vec();
            m.extend_from_slice(name);
            m.push(b'\n');
            transform_error_msg(ctxt, ptr::null_mut(), pool_inst(ctxt, elem), &m);
            return ptr::null_mut();
        }
        eval_global_variable(elem, ctxt)
    } else {
        (*elem).value
    }
}

/// The value of `$name`: a local of the current template first, then a
/// global; when there is none and `report`, "Variable '%s' has not been
/// declared." at the instruction. A local whose evaluation failed has no
/// value and is not reported.
///
/// # Safety
///
/// `ctxt` is a live transformation.
unsafe fn lookup(
    ctxt: *mut _xsltTransformContext,
    name: &[u8],
    uri: Option<&[u8]>,
    report: bool,
) -> Option<XPathValue> {
    if (*ctxt).varsNr != 0 {
        let var = stack_lookup(ctxt, name, uri);
        if !var.is_null() {
            return (!(*var).value.is_null()).then(|| object_to_xpathvalue_pub((*var).value));
        }
    }
    let value = global_variable_lookup(ctxt, name, uri);
    if value.is_null() {
        if report {
            super::report_undeclared_variable(
                ctxt,
                uri.map(String::from_utf8_lossy).as_deref(),
                &String::from_utf8_lossy(name),
            );
        }
        return None;
    }
    Some(object_to_xpathvalue_pub(value))
}

/// `xsltXPathVariableLookup`: the value of `$name` for an XPath
/// expression of the transformation.
///
/// # Safety
///
/// `ctxt` is a live transformation.
pub(crate) unsafe fn xpath_variable_lookup(
    ctxt: *mut _xsltTransformContext,
    name: &[u8],
    uri: Option<&[u8]>,
) -> Option<XPathValue> {
    lookup(ctxt, name, uri, true)
}

/// `xsltVariableLookup`: the same lookup without the report, as a new
/// object the caller frees.
///
/// # Safety
///
/// `ctxt` is a live transformation.
pub(crate) unsafe fn variable_lookup_object(
    ctxt: *mut _xsltTransformContext,
    name: &[u8],
    uri: Option<&[u8]>,
) -> *mut _xmlXPathObject {
    lookup(ctxt, name, uri, false).map_or(ptr::null_mut(), |v| {
        crate::libxml2::abi::exports_xml2::xpath_arg_to_object(v)
    })
}

/// The same lookup for the C API: a new object the caller frees.
///
/// # Safety
///
/// `ctxt` is a live transformation.
pub(crate) unsafe fn xpath_variable_lookup_object(
    ctxt: *mut _xsltTransformContext,
    name: &[u8],
    uri: Option<&[u8]>,
) -> *mut _xmlXPathObject {
    xpath_variable_lookup(ctxt, name, uri).map_or(ptr::null_mut(), |v| {
        crate::libxml2::abi::exports_xml2::xpath_arg_to_object(v)
    })
}

/// Scanner of xsltEvalGlobalVariables: compute one global.
unsafe extern "C" fn eval_global_wrapper(
    payload: *mut c_void,
    data: *mut c_void,
    _name: *const xmlChar,
) {
    eval_global_variable(
        payload.cast::<_xsltStackElem>(),
        data.cast::<_xsltTransformContext>(),
    );
}

/// The declarations of `style` (its `variables` list holds the newest
/// first), in document order.
///
/// # Safety
///
/// `style` is a live stylesheet.
unsafe fn declarations(style: *mut _xsltStylesheet) -> Vec<*mut _xsltStackElem> {
    let mut v = Vec::new();
    let mut cur = (*style).variables;
    while !cur.is_null() {
        v.push(cur);
        cur = (*cur).next;
    }
    v.reverse();
    v
}

/// The expanded name of a stylesheet declaration, resolved on its
/// element.
///
/// # Safety
///
/// `decl` is a live element of a stylesheet's list.
pub(crate) unsafe fn declared_name(
    decl: *mut _xsltStackElem,
) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    let raw = bytes((*decl).name)?;
    Some(expanded_name(super::global_elem(decl), raw))
}

/// `xsltProcessUserParamInternal`: a caller's parameter `name` (a QName
/// of the stylesheet's root, or `{uri}local`), with `value` an XPath
/// expression to evaluate now when `eval`, or a string.
///
/// # Safety
///
/// `ctxt` is a live transformation.
pub(crate) unsafe fn process_user_param(
    ctxt: *mut _xsltTransformContext,
    name: &[u8],
    value: &[u8],
    eval: bool,
) -> c_int {
    let style = (*ctxt).style;
    if style.is_null() {
        return -1;
    }
    let (local, uri): (Vec<u8>, Option<Vec<u8>>) = if name.first() == Some(&b'{') {
        match name.iter().position(|&b| b == b'}') {
            Some(close) => (name[close + 1..].to_vec(), Some(name[1..close].to_vec())),
            None => {
                let mut m = b"user param : malformed parameter name : ".to_vec();
                m.extend_from_slice(name);
                m.push(b'\n');
                transform_error_msg(ctxt, style, ptr::null_mut(), &m);
                (name.to_vec(), None)
            }
        }
    } else if let Some(colon) = name.iter().position(|&b| b == b':').filter(|&c| c > 0) {
        let root = crate::libxml2::xml::tree::doc_get_root_element((*style).doc);
        let (local, uri) = expanded_name(root, name);
        if uri.is_none() {
            let mut m = b"user param : no namespace bound to prefix ".to_vec();
            m.extend_from_slice(&name[..colon]);
            m.push(b'\n');
            transform_error_msg(ctxt, style, ptr::null_mut(), &m);
        }
        (local, uri)
    } else {
        (name.to_vec(), None)
    };
    if !pool_lookup(ctxt, &local, uri.as_deref()).is_null() {
        let mut m = b"Global parameter ".to_vec();
        m.extend_from_slice(&local);
        m.extend_from_slice(b" already defined\n");
        transform_error_msg(ctxt, style, ptr::null_mut(), &m);
    }
    // Variables are not overwritten by parameters from the caller (C
    // looks in the principal stylesheet's list, once per stylesheet).
    let mut s = style;
    while !s.is_null() {
        for decl in declarations(style) {
            if (*decl).flags & (XSLT_VAR_PARAM | XSLT_VAR_INTERNAL) == 0 {
                if let Some((l, u)) = declared_name(decl) {
                    if l == local && u == uri {
                        return 0;
                    }
                }
            }
        }
        s = crate::libxml2::abi::exports_xslt_apply::xsltNextImport(s);
    }
    let elem = new_elem(&local, uri.as_deref(), Some(value));
    if elem.is_null() {
        return -1;
    }
    (*elem).flags |= XSLT_VAR_PARAM;
    (*elem).computed = 1;
    if eval {
        let result = eval_top_level(ctxt, (*elem).select, ptr::null_mut());
        if result.is_null() {
            xsltFreeStackElem(elem);
            let mut m = b"Evaluating user parameter ".to_vec();
            m.extend_from_slice(&local);
            m.extend_from_slice(b" failed\n");
            transform_error_msg(ctxt, style, ptr::null_mut(), &m);
            (*ctxt).state = XSLT_STATE_STOPPED;
            return -1;
        }
        (*elem).value = result;
    } else {
        (*elem).value = xmlXPathNewCString((*elem).select);
    }
    if !pool_add(ctxt, elem, ptr::null_mut()) {
        xsltFreeStackElem(elem);
        let mut m = b"Global parameter ".to_vec();
        m.extend_from_slice(&local);
        m.extend_from_slice(b" already defined\n");
        transform_error_msg(ctxt, style, ptr::null_mut(), &m);
    }
    0
}

/// `xsltEvalGlobalVariables`: the declarations of the stylesheet and its
/// imports join the pool, unless a caller's parameter or a declaration of
/// higher precedence has the name, and every global is computed.
///
/// # Safety
///
/// `ctxt` is a live transformation.
pub(crate) unsafe fn eval_global_variables(ctxt: *mut _xsltTransformContext) -> c_int {
    if (*ctxt).document.is_null() {
        return -1;
    }
    let mut style = (*ctxt).style;
    while !style.is_null() {
        for decl in declarations(style) {
            if (*decl).flags & XSLT_VAR_INTERNAL != 0 {
                continue;
            }
            let Some((local, uri)) = declared_name(decl) else {
                continue;
            };
            let inst = super::global_elem(decl);
            let def = pool_lookup(ctxt, &local, uri.as_deref());
            if def.is_null() {
                let elem = new_elem(&local, uri.as_deref(), bytes((*decl).select));
                if elem.is_null() {
                    return -1;
                }
                (*elem).flags |= (*decl).flags & XSLT_VAR_PARAM;
                (*elem).tree = (*decl).tree;
                if !pool_add(ctxt, elem, inst) {
                    xsltFreeStackElem(elem);
                    return -1;
                }
            } else if (*decl).flags & XSLT_VAR_PARAM == 0 {
                // A redefinition from another stylesheet is not reported.
                let def_inst = pool_inst(ctxt, def);
                if !inst.is_null() && !def_inst.is_null() && (*inst).doc == (*def_inst).doc {
                    let mut m = b"Global variable ".to_vec();
                    m.extend_from_slice(&local);
                    m.extend_from_slice(b" already defined\n");
                    transform_error_msg(ctxt, style, inst, &m);
                    (*style).errors += 1;
                }
            }
        }
        style = crate::libxml2::abi::exports_xslt_apply::xsltNextImport(style);
    }
    hash::hash_scan(
        pool_table(ctxt),
        Some(eval_global_wrapper),
        ctxt.cast::<c_void>(),
    );
    0
}

/// Whether `node` is an element, for the callers that walk a template's
/// leading `xsl:param` elements.
///
/// # Safety
///
/// `node` is a live node.
pub(crate) unsafe fn is_element(node: *mut _xmlNode) -> bool {
    (*node).type_ == xmlElementType::XML_ELEMENT_NODE as c_int
}
