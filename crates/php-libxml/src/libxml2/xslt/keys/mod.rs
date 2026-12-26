// Derived from libxslt 1.1.39 keys.c (unchanged in 1.1.45). Similarity metric to original: 54%
// Also draws on xsltParseStylesheetKey of xslt.c, xsltKeyFunction of functions.c, xsltCountKeys
// of transform.c and xsltComputeAllKeys of pattern.c, through libxml-rs 0.1.0-alpha.60
// src/xslt/keys/mod.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT keys: `xsl:key` and the key() function, as libxslt 1.1.39 keys.c.
//!
//! `xsl:key` compiles into a key definition on the stylesheet: its 'match'
//! pattern becomes the XPath expression `//pattern` (one `//` per `|`
//! alternative) and its 'use' an XPath expression, both compiled with
//! `XML_XPATH_NOVAR`. Keys are computed per document, on demand: the first
//! key() call on a document (or the first template lookup, when a template's
//! pattern ends in key()) evaluates every definition there, and each table
//! is an `xmlHash` from a key value to the node-set of the nodes it indexes.
//! A key whose 'use' calls key() is computed when that key is first needed
//! (`keyInitLevel`), and one that needs itself is reported as recursive.

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::exports_xml2::{
    xmlGetNsList, xmlHashAddEntry, xmlHashCreate, xmlHashFree, xmlHashLookup, xmlStrdup,
    xmlXPathCastToString, xmlXPathFreeCompExpr, xmlXPathFreeNodeSet, xmlXPathFreeObject,
    xmlXPathNodeSetCreate,
};
use crate::libxml2::abi::exports_xslt_apply::xsltNextImport;
use crate::libxml2::abi::exports_xslt_avt::xsltGetQNameURI;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::xpath::exports::{
    xmlXPathCastNodeToString, xmlXPathCompiledEval, xmlXPathNodeSetAdd,
};
use crate::libxml2::xslt::errors::transform_error_msg;
use crate::libxml2::xslt::transform::XSLT_STATE_STOPPED;
use std::ffi::c_void;
use std::os::raw::{c_char, c_int};
use std::ptr;

/// The bytes of a NUL-terminated string (empty for NULL).
unsafe fn cbytes<'a>(s: *const xmlChar) -> &'a [u8] {
    if s.is_null() {
        &[]
    } else {
        core::slice::from_raw_parts(s, libc::strlen(s.cast::<c_char>()))
    }
}

/// xmlStrEqual: both NULL, or the same bytes.
unsafe fn str_equal(a: *const xmlChar, b: *const xmlChar) -> bool {
    if a == b {
        return true;
    }
    if a.is_null() || b.is_null() {
        return false;
    }
    cbytes(a) == cbytes(b)
}

/// A copy of `bytes` from xmlMalloc, NUL-terminated (xmlStrndup).
unsafe fn dup_bytes(bytes: &[u8]) -> *mut xmlChar {
    crate::libxml2::xml::string::bytes_to_xmlstr(bytes)
}

/// `"head" + s + "tail"` as bytes, for the formatted messages.
fn message(head: &[u8], s: &[u8], tail: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(head.len() + s.len() + tail.len());
    m.extend_from_slice(head);
    m.extend_from_slice(s);
    m.extend_from_slice(tail);
    m
}

/// IS_XSLT_REAL_NODE (xsltInternals.h).
unsafe fn is_xslt_real_node(n: *mut _xmlNode) -> bool {
    if n.is_null() {
        return false;
    }
    let t = (*n).type_;
    t == XML_ELEMENT_NODE as c_int
        || t == XML_TEXT_NODE as c_int
        || t == XML_CDATA_SECTION_NODE as c_int
        || t == XML_ATTRIBUTE_NODE as c_int
        || t == XML_DOCUMENT_NODE as c_int
        || t == XML_HTML_DOCUMENT_NODE as c_int
        || t == XML_COMMENT_NODE as c_int
        || t == XML_PI_NODE as c_int
}

// ── Key definitions and tables ───────────────────────────────────────────

/// xsltNewKeyDef.
unsafe fn new_key_def(name: *const xmlChar, name_uri: *const xmlChar) -> *mut _xsltKeyDef {
    let cur = libc::calloc(1, core::mem::size_of::<_xsltKeyDef>()).cast::<_xsltKeyDef>();
    if cur.is_null() {
        transform_error_msg(
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            b"xsltNewKeyDef : malloc failed\n",
        );
        return ptr::null_mut();
    }
    if !name.is_null() {
        (*cur).name = xmlStrdup(name);
    }
    if !name_uri.is_null() {
        (*cur).nameURI = xmlStrdup(name_uri);
    }
    cur
}

/// Free a key definition (xsltFreeKeyDef).
///
/// # SAFETY
///
/// - `keyd` is NULL or a definition from this module, not yet freed.
pub unsafe fn xsltFreeKeyDef(keyd: *mut _xsltKeyDef) {
    if keyd.is_null() {
        return;
    }
    if !(*keyd).comp.is_null() {
        xmlXPathFreeCompExpr((*keyd).comp);
    }
    if !(*keyd).usecomp.is_null() {
        xmlXPathFreeCompExpr((*keyd).usecomp);
    }
    for s in [
        (*keyd).name,
        (*keyd).nameURI,
        (*keyd).r#match,
        (*keyd).r#use,
    ] {
        if !s.is_null() {
            xmlFreeImpl(s.cast::<c_void>());
        }
    }
    if !(*keyd).nsList.is_null() {
        xmlFreeImpl((*keyd).nsList.cast::<c_void>());
    }
    libc::free(keyd.cast::<c_void>());
}

/// Free the key definitions of a stylesheet (xsltFreeKeys).
///
/// # SAFETY
///
/// - `style` is NULL or a valid stylesheet.
pub unsafe fn xsltFreeKeys(style: *mut _xsltStylesheet) {
    if style.is_null() {
        return;
    }
    let mut keyd = (*style).keys.cast::<_xsltKeyDef>();
    (*style).keys = ptr::null_mut();
    while !keyd.is_null() {
        let next = (*keyd).next;
        xsltFreeKeyDef(keyd);
        keyd = next;
    }
}

/// xsltNewKeyTable: a table whose `keys` is an `xmlHashCreate(0)` from key
/// values to node-sets.
///
/// # SAFETY
///
/// - `name` and `name_uri` are NULL or NUL-terminated.
pub(crate) unsafe fn xsltNewKeyTable(
    name: *const xmlChar,
    name_uri: *const xmlChar,
) -> *mut _xsltKeyTable {
    let cur = libc::calloc(1, core::mem::size_of::<_xsltKeyTable>()).cast::<_xsltKeyTable>();
    if cur.is_null() {
        transform_error_msg(
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            b"xsltNewKeyTable : malloc failed\n",
        );
        return ptr::null_mut();
    }
    if !name.is_null() {
        (*cur).name = xmlStrdup(name);
    }
    if !name_uri.is_null() {
        (*cur).nameURI = xmlStrdup(name_uri);
    }
    (*cur).keys = xmlHashCreate(0);
    cur
}

/// xsltFreeNodeSetEntry: the deallocator of a key table's entries.
unsafe extern "C" fn free_node_set_entry(payload: *mut c_void, _name: *mut xmlChar) {
    xmlXPathFreeNodeSet(payload.cast::<_xmlNodeSet>());
}

/// Free one key table (xsltFreeKeyTable).
///
/// # SAFETY
///
/// - `keyt` is NULL or a table from [`xsltNewKeyTable`], not yet freed.
pub unsafe fn xsltFreeKeyTable(keyt: *mut _xsltKeyTable) {
    if keyt.is_null() {
        return;
    }
    if !(*keyt).name.is_null() {
        xmlFreeImpl((*keyt).name.cast::<c_void>());
    }
    if !(*keyt).nameURI.is_null() {
        xmlFreeImpl((*keyt).nameURI.cast::<c_void>());
    }
    if !(*keyt).keys.is_null() {
        xmlHashFree((*keyt).keys, Some(free_node_set_entry));
    }
    libc::free(keyt.cast::<c_void>());
}

/// Free the key tables of a document (xsltFreeDocumentKeys).
///
/// # SAFETY
///
/// - `idoc` is NULL or a valid document info.
pub unsafe fn xsltFreeDocumentKeys(idoc: *mut _xsltDocument) {
    if idoc.is_null() {
        return;
    }
    let mut keyt = (*idoc).keys.cast::<_xsltKeyTable>();
    (*idoc).keys = ptr::null_mut();
    while !keyt.is_null() {
        let next = (*keyt).next;
        xsltFreeKeyTable(keyt);
        keyt = next;
    }
}

// ── xsl:key ──────────────────────────────────────────────────────────────

/// skipString: the offset after the string literal at `end`, `end` itself
/// when there is none there, or `None` when it is not closed.
fn skip_string(cur: &[u8], mut end: usize) -> Option<usize> {
    let limit = match cur.get(end) {
        Some(&c @ (b'\'' | b'"')) => c,
        _ => return Some(end),
    };
    end += 1;
    while let Some(&c) = cur.get(end) {
        if c == limit {
            return Some(end + 1);
        }
        end += 1;
    }
    None
}

/// skipPredicate: the offset after the predicate at `end`, `end` itself
/// when there is none there, or `None` when it is not closed.
fn skip_predicate(cur: &[u8], mut end: usize) -> Option<usize> {
    if cur.get(end) != Some(&b'[') {
        return Some(end);
    }
    end += 1;
    let mut level = 0;
    while let Some(&c) = cur.get(end) {
        if c == b'\'' || c == b'"' {
            end = skip_string(cur, end)?;
            continue;
        } else if c == b'[' {
            level += 1;
        } else if c == b']' {
            if level == 0 {
                return Some(end + 1);
            }
            level -= 1;
        }
        end += 1;
    }
    None
}

/// The XPath expression keys.c builds from a 'match' pattern: `//` before
/// each `|` alternative that does not start with `/`, the leading blanks
/// kept. `Err(true)` is a malformed predicate, `Err(false)` an empty
/// alternative.
fn key_match_expression(m: &[u8]) -> Result<Vec<u8>, bool> {
    let mut pattern: Vec<u8> = Vec::new();
    let mut current = 0;
    while current < m.len() {
        let start = current;
        while current < m.len() && matches!(m[current], b' ' | b'\t' | b'\n' | b'\r') {
            current += 1;
        }
        let mut end = current;
        while end < m.len() && m[end] != b'|' {
            if m[end] == b'[' {
                match skip_predicate(m, end) {
                    Some(e) if e > 0 => end = e,
                    _ => return Err(true),
                }
            } else {
                end += 1;
            }
        }
        if current == end {
            return Err(false);
        }
        if m[start] != b'/' {
            pattern.extend_from_slice(b"//");
        }
        pattern.extend_from_slice(&m[start..end]);
        if end < m.len() && m[end] == b'|' {
            pattern.push(b'|');
            end += 1;
        }
        current = end;
    }
    if pattern.is_empty() {
        return Err(false);
    }
    Ok(pattern)
}

/// xsltXPathCompileFlags(style, expr, XML_XPATH_NOVAR): compile `expr` with
/// variable references forbidden. A failure reports xpath.c's message
/// ("Forbidden variable", "Invalid expression") on the generic channel, as
/// the principal stylesheet's XPath context, which has no error handler,
/// does, and gives NULL.
unsafe fn compile_novar(expr: *const xmlChar) -> *mut c_void {
    let text = String::from_utf8_lossy(cbytes(expr));
    match crate::libxml2::abi::exports_xml2::xpath_compile_store_flags(&text, true) {
        Ok(comp) => comp,
        Err(e) => {
            let (_, msg) =
                crate::libxml2::xml::xpath::exports::compile_error_code_message(e.error_code);
            crate::libxml2::xslt::compiler::report_xpath_compile_error(msg);
            ptr::null_mut()
        }
    }
}

/// Add a key definition to a stylesheet (keys.c xsltAddKey). The definition
/// is appended, so that keys depending on each other resolve in the order
/// the stylesheet gives them; one whose 'match' is malformed or empty is
/// dropped.
///
/// # SAFETY
///
/// - `style` is a valid stylesheet, `inst` the `xsl:key` element (or NULL);
///   the strings are NULL or NUL-terminated.
pub unsafe fn xsltAddKey(
    style: *mut _xsltStylesheet,
    name: *const xmlChar,
    name_uri: *const xmlChar,
    r#match: *const xmlChar,
    r#use: *const xmlChar,
    inst: *mut _xmlNode,
) -> c_int {
    if style.is_null() || name.is_null() || r#match.is_null() || r#use.is_null() {
        return -1;
    }
    let key = new_key_def(name, name_uri);
    if key.is_null() {
        return -1;
    }
    (*key).r#match = xmlStrdup(r#match);
    (*key).r#use = xmlStrdup(r#use);
    (*key).inst = inst;
    if !inst.is_null() {
        (*key).nsList = xmlGetNsList((*inst).doc, inst);
    }
    let mut i = 0;
    if !(*key).nsList.is_null() {
        while !(*(*key).nsList.add(i)).is_null() {
            i += 1;
        }
    }
    (*key).nsNr = c_int::try_from(i).unwrap_or(c_int::MAX);

    let pattern = match key_match_expression(cbytes(r#match)) {
        Ok(p) => p,
        Err(malformed) => {
            if malformed {
                // No newline: C's message runs into the next one.
                let m = message(
                    b"xsl:key : 'match' pattern is malformed: ",
                    cbytes((*key).r#match),
                    b"",
                );
                transform_error_msg(ptr::null_mut(), style, inst, &m);
            } else {
                transform_error_msg(
                    ptr::null_mut(),
                    style,
                    inst,
                    b"xsl:key : 'match' pattern is empty\n",
                );
            }
            (*style).errors += 1;
            xsltFreeKeyDef(key);
            return 0;
        }
    };
    let cpattern = dup_bytes(&pattern);
    (*key).comp = compile_novar(cpattern);
    if (*key).comp.is_null() {
        let m = message(
            b"xsl:key : 'match' pattern compilation failed '",
            &pattern,
            b"'\n",
        );
        transform_error_msg(ptr::null_mut(), style, inst, &m);
        (*style).errors += 1;
    }
    (*key).usecomp = compile_novar(r#use);
    if (*key).usecomp.is_null() {
        let m = message(
            b"xsl:key : 'use' expression compilation failed '",
            cbytes(r#use),
            b"'\n",
        );
        transform_error_msg(ptr::null_mut(), style, inst, &m);
        (*style).errors += 1;
    }
    if !cpattern.is_null() {
        xmlFreeImpl(cpattern.cast::<c_void>());
    }

    if (*style).keys.is_null() {
        (*style).keys = key.cast::<c_void>();
    } else {
        let mut prev = (*style).keys.cast::<_xsltKeyDef>();
        while !(*prev).next.is_null() {
            prev = (*prev).next;
        }
        (*prev).next = key;
    }
    (*key).next = ptr::null_mut();
    0
}

/// xmlGetNsProp(node, name, NULL) as an owned string, or NULL.
unsafe fn get_prop(node: *mut _xmlNode, name: &std::ffi::CStr) -> *mut xmlChar {
    crate::libxml2::abi::exports_xml2::xmlGetNsProp(
        node,
        name.as_ptr().cast::<xmlChar>(),
        ptr::null(),
    )
}

/// Compile an `xsl:key` element (xslt.c xsltParseStylesheetKey).
///
/// # SAFETY
///
/// - `style` is a valid stylesheet and `key` NULL or a node of its document.
pub unsafe fn xslt_parse_stylesheet_key(style: *mut _xsltStylesheet, key: *mut _xmlNode) {
    if style.is_null() || key.is_null() || (*key).type_ != XML_ELEMENT_NODE as c_int {
        return;
    }
    let mut name: *mut xmlChar = ptr::null_mut();
    let mut name_uri: *mut xmlChar = ptr::null_mut();
    let mut r#match: *mut xmlChar = ptr::null_mut();
    let mut r#use: *mut xmlChar = ptr::null_mut();

    'parse: {
        let mut prop = get_prop(key, c"name");
        if prop.is_null() {
            transform_error_msg(
                ptr::null_mut(),
                style,
                key,
                b"xsl:key : error missing name\n",
            );
            (*style).errors += 1;
            break 'parse;
        }
        let uri = xsltGetQNameURI(key, &raw mut prop);
        if prop.is_null() {
            (*style).errors += 1;
            break 'parse;
        }
        name = prop;
        if !uri.is_null() {
            name_uri = xmlStrdup(uri);
        }

        r#match = get_prop(key, c"match");
        if r#match.is_null() {
            transform_error_msg(
                ptr::null_mut(),
                style,
                key,
                b"xsl:key : error missing match\n",
            );
            (*style).errors += 1;
            break 'parse;
        }
        r#use = get_prop(key, c"use");
        if r#use.is_null() {
            transform_error_msg(
                ptr::null_mut(),
                style,
                key,
                b"xsl:key : error missing use\n",
            );
            (*style).errors += 1;
            break 'parse;
        }
        xsltAddKey(style, name, name_uri, r#match, r#use, key);
    }

    for s in [r#use, r#match, name, name_uri] {
        if !s.is_null() {
            xmlFreeImpl(s.cast::<c_void>());
        }
    }
    if !(*key).children.is_null() {
        crate::libxml2::abi::exports_xslt_compile::xslt_parse_content_error(style, (*key).children);
    }
}

/// Count the key definitions of the stylesheet and its imports, and note
/// whether a template pattern ends in key() (transform.c xsltCountKeys). It
/// runs before the global variables are evaluated.
///
/// # SAFETY
///
/// - `ctxt` is a valid transform context.
pub unsafe fn xslt_count_keys(ctxt: *mut _xsltTransformContext) -> c_int {
    if ctxt.is_null() {
        return 0;
    }
    (*ctxt).hasTemplKeyPatterns = 0;
    let mut style = (*ctxt).style;
    while !style.is_null() {
        if crate::libxml2::xslt::patterns::style_has_key_match(style) {
            (*ctxt).hasTemplKeyPatterns = 1;
            break;
        }
        style = xsltNextImport(style);
    }
    (*ctxt).nbKeys = 0;
    let mut style = (*ctxt).style;
    while !style.is_null() {
        let mut keyd = (*style).keys.cast::<_xsltKeyDef>();
        while !keyd.is_null() {
            (*ctxt).nbKeys += 1;
            keyd = (*keyd).next;
        }
        style = xsltNextImport(style);
    }
    (*ctxt).nbKeys
}

// ── Computing and looking up keys ────────────────────────────────────────

/// The table of key (name, URI) on `idoc`, if it has been made.
unsafe fn find_table(
    idoc: *mut _xsltDocument,
    name: *const xmlChar,
    name_uri: *const xmlChar,
) -> *mut _xsltKeyTable {
    let mut table = (*idoc).keys.cast::<_xsltKeyTable>();
    while !table.is_null() {
        if name_uri.is_null() == (*table).nameURI.is_null()
            && str_equal((*table).name, name)
            && str_equal((*table).nameURI, name_uri)
        {
            return table;
        }
        table = (*table).next;
    }
    ptr::null_mut()
}

/// Look up a key value in the current document, `ctxt->document`, computing
/// its keys first if that has not been done (keys.c xsltGetKey). The
/// node-set belongs to the key table.
///
/// # SAFETY
///
/// - `ctxt` is a valid transform context; the strings are NULL or
///   NUL-terminated.
pub unsafe fn xsltGetKey(
    ctxt: *mut _xsltTransformContext,
    name: *const xmlChar,
    name_uri: *const xmlChar,
    value: *const xmlChar,
) -> *mut _xmlNodeSet {
    if ctxt.is_null() || name.is_null() || value.is_null() || (*ctxt).document.is_null() {
        return ptr::null_mut();
    }
    // Keys are computed on the first key access for a document.
    if (*(*ctxt).document).nbKeysComputed < (*ctxt).nbKeys
        && (*ctxt).keyInitLevel == 0
        && xsltInitAllDocKeys(ctxt) != 0
    {
        return ptr::null_mut();
    }
    let mut init_table = false;
    loop {
        let table = find_table((*ctxt).document, name, name_uri);
        if !table.is_null() {
            return xmlHashLookup((*table).keys, value).cast::<_xmlNodeSet>();
        }
        if (*ctxt).keyInitLevel != 0 && !init_table {
            // A key's 'use' needs this one: compute just it, then retry.
            init_doc_key_table(ctxt, name, name_uri);
            init_table = true;
            continue;
        }
        return ptr::null_mut();
    }
}

/// Compute the keys named (name, URI) on the current document
/// (keys.c xsltInitDocKeyTable).
unsafe fn init_doc_key_table(
    ctxt: *mut _xsltTransformContext,
    name: *const xmlChar,
    name_uri: *const xmlChar,
) -> c_int {
    let mut found = false;
    let mut style = (*ctxt).style;
    while !style.is_null() {
        let mut keyd = (*style).keys.cast::<_xsltKeyDef>();
        while !keyd.is_null() {
            if (*keyd).nameURI.is_null() == name_uri.is_null()
                && str_equal((*keyd).name, name)
                && str_equal((*keyd).nameURI, name_uri)
            {
                xsltInitCtxtKey(ctxt, (*ctxt).document, keyd);
                if (*(*ctxt).document).nbKeysComputed == (*ctxt).nbKeys {
                    return 0;
                }
                found = true;
            }
            keyd = (*keyd).next;
        }
        style = xsltNextImport(style);
    }
    if !found {
        let m = message(b"Failed to find key definition for ", cbytes(name), b"\n");
        transform_error_msg(ctxt, ptr::null_mut(), ptr::null_mut(), &m);
        (*ctxt).state = XSLT_STATE_STOPPED;
        return -1;
    }
    0
}

/// Compute every key not yet computed on the current document
/// (keys.c xsltInitAllDocKeys).
///
/// # SAFETY
///
/// - `ctxt` is a valid transform context whose `document` is set.
pub unsafe fn xsltInitAllDocKeys(ctxt: *mut _xsltTransformContext) -> c_int {
    if ctxt.is_null() {
        return -1;
    }
    if (*(*ctxt).document).nbKeysComputed == (*ctxt).nbKeys {
        return 0;
    }
    let mut style = (*ctxt).style;
    while !style.is_null() {
        let mut keyd = (*style).keys.cast::<_xsltKeyDef>();
        while !keyd.is_null() {
            if find_table((*ctxt).document, (*keyd).name, (*keyd).nameURI).is_null() {
                init_doc_key_table(ctxt, (*keyd).name, (*keyd).nameURI);
            }
            keyd = (*keyd).next;
        }
        style = xsltNextImport(style);
    }
    0
}

/// Compute one key definition for a document (keys.c xsltInitCtxtKey): its
/// 'match' is evaluated from the document node, and its 'use' once for each
/// matched node, with that node as the only node of the context list. A
/// node-set 'use' gives one value per node; any other value is converted to
/// a string. A failed evaluation stops the transformation.
///
/// # SAFETY
///
/// - `ctxt` is a valid transform context, `idoc` a document info and
///   `key_def` one of the stylesheet's definitions.
pub unsafe fn xsltInitCtxtKey(
    ctxt: *mut _xsltTransformContext,
    idoc: *mut _xsltDocument,
    key_def: *mut _xsltKeyDef,
) -> c_int {
    if ctxt.is_null() || idoc.is_null() || key_def.is_null() {
        return -1;
    }
    if (*key_def).comp.is_null() || (*key_def).usecomp.is_null() {
        return -1;
    }
    // Detect recursive keys.
    if (*ctxt).keyInitLevel > (*ctxt).nbKeys {
        let m = message(
            b"Key definition for ",
            cbytes((*key_def).name),
            b" is recursive\n",
        );
        transform_error_msg(ctxt, ptr::null_mut(), (*key_def).inst, &m);
        (*ctxt).state = XSLT_STATE_STOPPED;
        return -1;
    }
    (*ctxt).keyInitLevel += 1;

    let xpctxt = (*ctxt).xpathCtxt;
    (*idoc).nbKeysComputed += 1;
    // Save the context state.
    let old_inst = (*ctxt).inst;
    let old_doc_info = (*ctxt).document;
    let old_context_node = (*ctxt).node;
    let old_xp_node = (*xpctxt).node;
    let old_xp_doc = (*xpctxt).doc;
    let old_xp_pos = (*xpctxt).proximityPosition;
    let old_xp_size = (*xpctxt).contextSize;
    let old_xp_ns_nr = (*xpctxt).nsNr;
    let old_xp_namespaces = (*xpctxt).namespaces;

    (*ctxt).document = idoc;
    (*ctxt).node = (*idoc).doc.cast::<_xmlNode>();
    (*ctxt).inst = (*key_def).inst;
    (*xpctxt).doc = (*idoc).doc;
    (*xpctxt).node = (*idoc).doc.cast::<_xmlNode>();
    (*xpctxt).namespaces = (*key_def).nsList;
    (*xpctxt).nsNr = (*key_def).nsNr;

    let eval = move |comp: *mut c_void| {
        crate::libxml2::xslt::transform::with_in_scope_ns(ctxt, (*key_def).inst, || {
            xmlXPathCompiledEval(comp, xpctxt)
        })
    };

    let match_res = eval((*key_def).comp);
    let mut use_res: *mut _xmlXPathObject = ptr::null_mut();
    'run: {
        if match_res.is_null() {
            transform_error_msg(
                ctxt,
                ptr::null_mut(),
                (*key_def).inst,
                b"Failed to evaluate the 'match' expression.\n",
            );
            (*ctxt).state = XSLT_STATE_STOPPED;
            break 'run;
        }
        if (*match_res).type_ != xmlXPathObjectType::XPATH_NODESET as c_int {
            transform_error_msg(
                ctxt,
                ptr::null_mut(),
                (*key_def).inst,
                b"The 'match' expression did not evaluate to a node set.\n",
            );
            (*ctxt).state = XSLT_STATE_STOPPED;
            break 'run;
        }
        let match_list = (*match_res).nodesetval.cast::<_xmlNodeSet>();
        if match_list.is_null() || (*match_list).nodeNr <= 0 {
            break 'run;
        }
        // Several definitions may share a name: they fill one table.
        let mut table = find_table(idoc, (*key_def).name, (*key_def).nameURI);
        if table.is_null() {
            table = xsltNewKeyTable((*key_def).name, (*key_def).nameURI);
            if table.is_null() {
                break 'run;
            }
            (*table).next = (*idoc).keys.cast::<_xsltKeyTable>();
            (*idoc).keys = table.cast::<c_void>();
        }
        // XSLT 1.0: 'use' is evaluated with the node as the current node
        // and a node list holding just that node.
        (*xpctxt).contextSize = 1;
        (*xpctxt).proximityPosition = 1;

        let count = usize::try_from((*match_list).nodeNr).unwrap_or(0);
        for i in 0..count {
            let cur = *(*match_list).nodeTab.add(i);
            if !is_xslt_real_node(cur) {
                continue;
            }
            (*ctxt).node = cur;
            (*xpctxt).node = cur;
            if !use_res.is_null() {
                xmlXPathFreeObject(use_res);
            }
            use_res = eval((*key_def).usecomp);
            if use_res.is_null() {
                transform_error_msg(
                    ctxt,
                    ptr::null_mut(),
                    (*key_def).inst,
                    b"Failed to evaluate the 'use' expression.\n",
                );
                (*ctxt).state = XSLT_STATE_STOPPED;
                break;
            }
            let values: Vec<*mut xmlChar> =
                if (*use_res).type_ == xmlXPathObjectType::XPATH_NODESET as c_int {
                    let set = (*use_res).nodesetval.cast::<_xmlNodeSet>();
                    if set.is_null() || (*set).nodeNr == 0 {
                        continue;
                    }
                    let n = usize::try_from((*set).nodeNr).unwrap_or(0);
                    (0..n)
                        .map(|k| xmlXPathCastNodeToString(*(*set).nodeTab.add(k)))
                        .collect()
                } else if (*use_res).type_ == xmlXPathObjectType::XPATH_STRING as c_int {
                    // Consume the string value.
                    let s = (*use_res).stringval;
                    (*use_res).stringval = ptr::null_mut();
                    vec![s]
                } else {
                    vec![xmlXPathCastToString(use_res)]
                };
            for s in values {
                if s.is_null() {
                    continue;
                }
                let keylist = xmlHashLookup((*table).keys, s).cast::<_xmlNodeSet>();
                if keylist.is_null() {
                    let keylist = xmlXPathNodeSetCreate(cur);
                    if !keylist.is_null()
                        && xmlHashAddEntry((*table).keys, s, keylist.cast::<c_void>()) < 0
                    {
                        xmlXPathFreeNodeSet(keylist);
                    }
                } else {
                    xmlXPathNodeSetAdd(keylist, cur);
                }
                xmlFreeImpl(s.cast::<c_void>());
            }
        }
    }

    (*ctxt).keyInitLevel -= 1;
    // Restore the context state.
    (*xpctxt).node = old_xp_node;
    (*xpctxt).doc = old_xp_doc;
    (*xpctxt).nsNr = old_xp_ns_nr;
    (*xpctxt).namespaces = old_xp_namespaces;
    (*xpctxt).proximityPosition = old_xp_pos;
    (*xpctxt).contextSize = old_xp_size;
    (*ctxt).node = old_context_node;
    (*ctxt).document = old_doc_info;
    (*ctxt).inst = old_inst;
    if !use_res.is_null() {
        xmlXPathFreeObject(use_res);
    }
    if !match_res.is_null() {
        xmlXPathFreeObject(match_res);
    }
    0
}

/// Compute every key definition for a document (keys.c xsltInitCtxtKeys).
///
/// # SAFETY
///
/// - `ctxt` is a valid transform context and `idoc` a document info.
pub unsafe fn xsltInitCtxtKeys(ctxt: *mut _xsltTransformContext, idoc: *mut _xsltDocument) {
    if ctxt.is_null() || idoc.is_null() {
        return;
    }
    let mut style = (*ctxt).style;
    while !style.is_null() {
        let mut keyd = (*style).keys.cast::<_xsltKeyDef>();
        while !keyd.is_null() {
            xsltInitCtxtKey(ctxt, idoc, keyd);
            keyd = (*keyd).next;
        }
        style = xsltNextImport(style);
    }
}

/// Before a template lookup, compute the remaining keys of the current
/// document when a template pattern ends in key() (pattern.c
/// xsltGetTemplate and xsltComputeAllKeys).
///
/// # SAFETY
///
/// - `ctxt` is a valid transform context and `node` NULL or a valid node.
pub unsafe fn compute_keys_for_template_lookup(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
) -> c_int {
    if ctxt.is_null()
        || (*ctxt).hasTemplKeyPatterns == 0
        || (!(*ctxt).document.is_null() && (*(*ctxt).document).nbKeysComputed >= (*ctxt).nbKeys)
    {
        return 0;
    }
    if node.is_null() {
        transform_error_msg(
            ctxt,
            ptr::null_mut(),
            (*ctxt).inst,
            b"Internal error in xsltComputeAllKeys(): Bad arguments.\n",
        );
        return -1;
    }
    if (*ctxt).document.is_null() {
        // Only a result tree fragment has no document info.
        let doc = (*node).doc;
        if doc.is_null() {
            return -1;
        }
        if !(*doc)._private.is_null() {
            transform_error_msg(
                ctxt,
                ptr::null_mut(),
                (*ctxt).inst,
                b"Internal error in xsltComputeAllKeys(): The context's document info doesn't match the document info of the current result tree.\n",
            );
            (*ctxt).state = XSLT_STATE_STOPPED;
            return -1;
        }
        (*ctxt).document = crate::libxml2::abi::exports_xslt_util::xsltNewDocument(ctxt, doc);
        if (*ctxt).document.is_null() {
            return -1;
        }
    }
    xsltInitAllDocKeys(ctxt)
}

// ── key() ────────────────────────────────────────────────────────────────

/// The document info key() uses for `doc` (functions.c xsltKeyFunction): a
/// result tree fragment carries its own on `_private`, made on first use;
/// any other document is found with xsltFindDocument, a document loaded by
/// document() getting one on first use.
unsafe fn key_document_info(
    tctxt: *mut _xsltTransformContext,
    doc: *mut _xmlDoc,
) -> *mut _xsltDocument {
    if crate::libxml2::xslt::documents::is_result_tree_fragment(tctxt, doc) {
        if (*doc)._private.is_null() {
            // xsltNewDocument does not chain a fragment's info to docList.
            let info =
                libc::calloc(1, core::mem::size_of::<_xsltDocument>()).cast::<_xsltDocument>();
            if info.is_null() {
                return ptr::null_mut();
            }
            (*info).doc = doc;
            (*doc)._private = info.cast::<c_void>();
        }
        return (*doc)._private.cast::<_xsltDocument>();
    }
    let info = crate::libxml2::abi::exports_xslt_util::xsltFindDocument(tctxt, doc);
    if info.is_null() && crate::libxml2::xslt::documents::is_loaded_document(tctxt, doc) {
        return crate::libxml2::abi::exports_xslt_util::xsltNewDocument(tctxt, doc);
    }
    info
}

/// Free the key information a result tree fragment got from key(), before
/// the fragment itself is freed (variables.c xsltFreeRVTs).
///
/// # SAFETY
///
/// - `doc` is NULL or a result tree fragment not yet freed.
pub(crate) unsafe fn free_fragment_keys(doc: *mut _xmlDoc) {
    if doc.is_null() || (*doc)._private.is_null() {
        return;
    }
    let info = (*doc)._private.cast::<_xsltDocument>();
    xsltFreeDocumentKeys(info);
    libc::free(info.cast::<c_void>());
    (*doc)._private = ptr::null_mut();
}

/// The nodes key() gives for one key (local name and URI) and one string
/// value, from the document of `context_node` (functions.c
/// xsltKeyFunction): appended to `out`, skipping those already there.
/// `Err(())` when the document has no document info, after the error is
/// reported and the transformation stopped.
///
/// # SAFETY
///
/// - `tctxt` is a valid transform context, `context_node` NULL or a valid
///   node, and the strings NULL or NUL-terminated.
pub(crate) unsafe fn key_function_lookup(
    tctxt: *mut _xsltTransformContext,
    context_node: *mut _xmlNode,
    key: *const xmlChar,
    key_uri: *const xmlChar,
    value: *const xmlChar,
    out: &mut Vec<*mut _xmlNode>,
) -> Result<(), ()> {
    if context_node.is_null() {
        transform_error_msg(
            tctxt,
            ptr::null_mut(),
            (*tctxt).inst,
            b"Internal error in xsltKeyFunction(): The context node is not set on the XPath context.\n",
        );
        (*tctxt).state = XSLT_STATE_STOPPED;
        return Err(());
    }
    // The owner element of a namespace node is on its `next`.
    let tmp_node = if (*context_node).type_ == XML_NAMESPACE_DECL as c_int {
        let ns = context_node.cast::<_xmlNs>();
        let owner = (*ns).next.cast::<_xmlNode>();
        if !owner.is_null() && (*owner).type_ == XML_ELEMENT_NODE as c_int {
            owner
        } else {
            ptr::null_mut()
        }
    } else {
        context_node
    };
    if tmp_node.is_null() || (*tmp_node).doc.is_null() {
        transform_error_msg(
            tctxt,
            ptr::null_mut(),
            (*tctxt).inst,
            b"Internal error in xsltKeyFunction(): Couldn't get the doc of the XPath context node.\n",
        );
        return Err(());
    }
    let old_doc_info = (*tctxt).document;
    if (*tctxt).document.is_null() || (*(*tctxt).document).doc != (*tmp_node).doc {
        (*tctxt).document = key_document_info(tctxt, (*tmp_node).doc);
        if (*tctxt).document.is_null() {
            transform_error_msg(
                tctxt,
                ptr::null_mut(),
                (*tctxt).inst,
                b"Internal error in xsltKeyFunction(): Could not get the document info of a context doc.\n",
            );
            (*tctxt).state = XSLT_STATE_STOPPED;
            (*tctxt).document = old_doc_info;
            return Err(());
        }
    }
    let nodelist = xsltGetKey(tctxt, key, key_uri, value);
    (*tctxt).document = old_doc_info;
    if !nodelist.is_null() {
        let n = usize::try_from((*nodelist).nodeNr).unwrap_or(0);
        for i in 0..n {
            let node = *(*nodelist).nodeTab.add(i);
            if !out.contains(&node) {
                out.push(node);
            }
        }
    }
    Ok(())
}

/// key()'s first argument split into the key's local name, its namespace
/// URI (the prefix resolved by `lookup`) and, when the prefix is bound to
/// nothing, that prefix (functions.c xsltKeyFunction).
pub(crate) fn key_function_name(
    qname: &[u8],
    lookup: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> (Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>) {
    // xmlSplitQName2: no split for a leading or trailing colon.
    match qname.iter().position(|&b| b == b':') {
        Some(i) if i > 0 && i + 1 < qname.len() => {
            let prefix = &qname[..i];
            let local = qname[i + 1..].to_vec();
            let uri = if prefix == b"xml" {
                let x = crate::libxml2::abi::constants::XML_XML_NAMESPACE;
                Some(x[..x.len() - 1].to_vec())
            } else {
                lookup(prefix)
            };
            let unbound = uri.is_none().then(|| prefix.to_vec());
            (local, uri, unbound)
        }
        _ => (qname.to_vec(), None, None),
    }
}

/// Report key()'s unbound prefix ("key() : prefix %s is not bound").
///
/// # SAFETY
///
/// - `tctxt` is a valid transform context.
pub(crate) unsafe fn report_unbound_key_prefix(tctxt: *mut _xsltTransformContext, prefix: &[u8]) {
    let m = message(b"key() : prefix ", prefix, b" is not bound\n");
    transform_error_msg(tctxt, ptr::null_mut(), (*tctxt).inst, &m);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NULL arguments are rejected before anything is dereferenced.
    #[test]
    fn test_null_args() {
        // SAFETY: every function returns on a NULL argument first.
        unsafe {
            assert_eq!(
                xsltAddKey(
                    ptr::null_mut(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null_mut()
                ),
                -1
            );
            xsltFreeKeys(ptr::null_mut());
            xsltFreeKeyDef(ptr::null_mut());
            xsltFreeKeyTable(ptr::null_mut());
            xsltFreeDocumentKeys(ptr::null_mut());
            assert!(xsltGetKey(ptr::null_mut(), ptr::null(), ptr::null(), ptr::null()).is_null());
        }
    }

    /// The XPath expression made from a 'match' pattern (keys.c xsltAddKey).
    #[test]
    fn test_key_match_expression() {
        let ok = |m: &str| String::from_utf8(key_match_expression(m.as_bytes()).unwrap()).unwrap();
        assert_eq!(ok("i"), "//i");
        assert_eq!(ok("i|j"), "//i|//j");
        assert_eq!(ok("i|"), "//i|");
        assert_eq!(ok("/"), "/");
        assert_eq!(ok("i[@v='a|b' or @n=2]|j"), "//i[@v='a|b' or @n=2]|//j");
        assert_eq!(ok(" /a"), "// /a");
        assert_eq!(key_match_expression(b""), Err(false));
        assert_eq!(key_match_expression(b"|i"), Err(false));
        assert_eq!(key_match_expression(b"i["), Err(true));
        assert_eq!(key_match_expression(b"i['a]"), Err(true));
    }

    /// xsl:key, key() and the key(), id() and step patterns of templates:
    /// definitions with every error keys.c and xslt.c report, recursive and
    /// nested keys, namespaced names, key() in variables and patterns,
    /// pattern priorities per union branch, `//`, absolute paths, element
    /// and attribute namespaces and node types, against php8.5 (libxslt
    /// 1.1.39, libxml2 2.9.14). Left out: a match of "i|", which C accepts
    /// through libxml2's streaming XPath compile; a key() pattern with a
    /// non-literal argument and a positional pattern predicate, which need
    /// pattern.c's compiler; document(), which needs a file.
    #[test]
    fn test_keys_match_php85() {
        use crate::libxml2::xslt::php_run::Want::{self, Fail, Import, Out};
        #[rustfmt::skip]
        let cases: &[(&str, &str, &str, Want)] = &[
            ("k-multi-use", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\" use=\"c\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', 'y')\"><n><xsl:value-of select=\"@n\"/></n></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\"><n>1</n><n>2</n></o>\n")),
            ("k-attr-use", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i|j\" use=\"@n\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', '1')\"><xsl:value-of select=\"name()\"/></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">ij</o>\n")),
            ("k-two-defs", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\" use=\"@v\"/><xsl:key name=\"k\" match=\"j\" use=\"'y'\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', 'y')|key('k','a')\"><xsl:value-of select=\"name()\"/></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">ij</o>\n")),
            ("k-bad-use-runtime", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\" use=\"p:nosuch()\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', 'y')\"><n><xsl:value-of select=\"@n\"/></n></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Fail),
            ("k-bad-use-compile", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\" use=\"][\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', 'y')\"><n><xsl:value-of select=\"@n\"/></n></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Import),
            ("k-bad-match", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i[\" use=\"c\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', 'y')\"><n><xsl:value-of select=\"@n\"/></n></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Import),
            ("k-empty-match", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"\" use=\"c\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', 'y')\"><n><xsl:value-of select=\"@n\"/></n></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Import),
            ("k-no-name", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key match=\"i\" use=\"c\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', 'y')\"><n><xsl:value-of select=\"@n\"/></n></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Import),
            ("k-no-match", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" use=\"c\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', 'y')\"><n><xsl:value-of select=\"@n\"/></n></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Import),
            ("k-no-use", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', 'y')\"><n><xsl:value-of select=\"@n\"/></n></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Import),
            ("k-undefined-key", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"count(key('nokey', 'y'))\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">0</o>\n")),
            ("k-recursive", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\" use=\"key('k', @v)/@n\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', 'y')\"><n><xsl:value-of select=\"@n\"/></n></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\"/>\n")),
            ("k-key-in-use", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k2\" match=\"c\" use=\".\"/><xsl:key name=\"k\" match=\"i\" use=\"count(key('k2', c))\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"count(key('k', '2'))\"/>,<xsl:value-of select=\"count(key('k', '3'))\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">1,1</o>\n")),
            ("k-number-use", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\" use=\"@n * 2\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"key('k', 4)/@v\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">b</o>\n")),
            ("k-nodeset-arg", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\" use=\"@n\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', //j/@n | //i/@n)\"><xsl:value-of select=\"@v\"/></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">ab</o>\n")),
            ("k-ns-key", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"p:k\" match=\"i\" use=\"@v\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"key('p:k', 'b')/@n\"/>|<xsl:value-of select=\"count(key('k', 'b'))\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">2|0</o>\n")),
            ("k-unbound-prefix", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\" use=\"@v\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"count(key('zz:k', 'b'))\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Fail),
            ("k-key-match-pattern", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\" use=\"@v\"/><xsl:template match=\"key('k','b')\"><hit n=\"{@n}\"/></xsl:template><xsl:template match=\"text()\"/></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<hit xmlns:p=\"urn:p\" n=\"2\"/>\n")),
            ("k-key-in-var", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\" use=\"@v\"/><xsl:variable name=\"g\" select=\"key('k','a')/@n\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"$g\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">1</o>\n")),
            ("k-doc-order", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"c|i\" use=\"'z'\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', 'z')\"><xsl:value-of select=\"name()\"/></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">iccic</o>\n")),
            ("k-var-in-use", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:variable name=\"x\" select=\"1\"/><xsl:key name=\"k\" match=\"i\" use=\"$x\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"count(key('k', 1))\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Import),
            ("k-key-1arg", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\" use=\"@v\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"count(key('k'))\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Fail),
            ("k-match-root", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"/\" use=\"'r'\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"count(key('k', 'r'))\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">1</o>\n")),
            ("k-match-attr", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"@n\" use=\".\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', '1')\"><xsl:value-of select=\"name(..)\"/></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">ij</o>\n")),
            ("k-match-text", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"text()\" use=\".\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"count(key('k', 'y'))\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">2</o>\n")),
            ("k-match-predicate-pipe", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i[@v='a|b' or @n=2]|j\" use=\"'z'\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"count(key('k', 'z'))\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">2</o>\n")),
            ("k-match-var", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:variable name=\"x\" select=\"1\"/><xsl:key name=\"k\" match=\"i[@n=$x]\" use=\"'z'\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"count(key('k', 'z'))\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Import),
            ("k-key-not-string-name", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"i\" use=\"@v\"/><xsl:template match=\"/\"><o><xsl:value-of select=\"count(key(1, 'a'))\"/></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Out("<o xmlns:p=\"urn:p\">0</o>\n")),
            ("k-match-not-nodeset", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:key name=\"k\" match=\"1\" use=\"@v\"/><xsl:template match=\"/\"><o><xsl:for-each select=\"key('k', 'y')\"><n><xsl:value-of select=\"@n\"/></n></xsl:for-each></o></xsl:template></xsl:stylesheet>", "<r><i n=\"1\" v=\"a\"><c>x</c><c>y</c></i><i n=\"2\" v=\"b\"><c>y</c></i><j n=\"1\"/></r>", Import),
            ("p2-parent-step", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"r/i\"><A n=\"{@n}\"/></xsl:template><xsl:template match=\"j/i\"><B n=\"{@n}\"/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<A n=\"1\"/><B n=\"2\"/><B n=\"3\"/>\n")),
            ("p2-ancestor", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"k//i\"><K n=\"{@n}\"/></xsl:template><xsl:template match=\"i\"><I n=\"{@n}\"/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<I n=\"1\"/><I n=\"2\"/><K n=\"3\"/>\n")),
            ("p2-absolute", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"/r/i\"><A n=\"{@n}\"/></xsl:template><xsl:template match=\"i\"><I n=\"{@n}\"/><xsl:apply-templates/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<A n=\"1\"/><I n=\"2\"/><I n=\"3\"/>\n")),
            ("p2-abs-desc", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"//i\"><D n=\"{@n}\"/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<D n=\"1\"/><D n=\"2\"/><D n=\"3\"/>\n")),
            ("p2-abs-r-desc", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"/r//c\"><C/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<C/><C/><C/>\n")),
            ("p2-prio-path", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"r/i\"><P/></xsl:template><xsl:template match=\"i\"><Q/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<P/><Q/><Q/>\n")),
            ("p2-prio-pred", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i[@n=1]\"><P/></xsl:template><xsl:template match=\"i\"><Q/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<P/><Q/><Q/>\n")),
            ("p2-prio-union", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i|zz/qq\"><U n=\"{@n}\"/></xsl:template><xsl:template match=\"*\"><S/><xsl:apply-templates/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<S/><U n=\"1\"/><S/><U n=\"2\"/><S/><S/><U n=\"3\"/>\n")),
            ("p2-prio-union2", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*\"><S/><xsl:apply-templates/></xsl:template><xsl:template match=\"i|zz/qq\"><U n=\"{@n}\"/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<S/><U n=\"1\"/><S/><U n=\"2\"/><S/><S/><U n=\"3\"/>\n")),
            ("p2-explicit-prio-union", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i|j/i\" priority=\"-1\"><U n=\"{@n}\"/></xsl:template><xsl:template match=\"*\"><S/><xsl:apply-templates/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<S/><S/><S/><S/><S/><S/><S/><S/><S/><S/>\n")),
            ("p2-id-pattern", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"id('x2')\"><ID n=\"{@n}\"/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<ID n=\"2\"/>\n")),
            ("p2-id-pattern-child", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"id('x1')/c\"><IC/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<IC/><IC/>\n")),
            ("p2-id-vs-name", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"id('x1')\"><ID/></xsl:template><xsl:template match=\"i\"><I/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<ID/><I/><I/>\n")),
            ("p2-key-pattern-child", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:key name=\"k\" match=\"i\" use=\"@v\"/><xsl:template match=\"key('k','a')/c\"><KC/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<KC/><KC/>\n")),
            ("p2-key-vs-name", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:key name=\"k\" match=\"i\" use=\"@v\"/><xsl:template match=\"key('k','a')\"><KEY/></xsl:template><xsl:template match=\"i\"><I/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<KEY/><I/><I/>\n")),
            ("p2-key-desc", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:key name=\"k\" match=\"k\" use=\"name()\"/><xsl:template match=\"key('k','k')//i\"><KD n=\"{@n}\"/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<KD n=\"3\"/>\n")),
            ("p2-key-prefixed-pattern", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:key name=\"p:k\" xmlns:p=\"urn:p\" match=\"i\" use=\"@v\"/><xsl:template match=\"key('p:k','a')\"><KP/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("")),
            ("p2-attr-path", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><xsl:apply-templates select=\"@*\"/></xsl:template><xsl:template match=\"i/@n\"><N v=\"{.}\"/></xsl:template><xsl:template match=\"@*\"><O/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<O/><N v=\"1\"/><O/><O/><N v=\"2\"/><O/><N v=\"3\"/>\n")),
            ("p2-root-child", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"/r\"><R/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<R/>\n")),
            ("p2-nested-path", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"k/j/i\"><KJI/></xsl:template><xsl:template match=\"j/i\"><JI/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\" n=\"1\" v=\"a\"><c>x</c><c>y</c></i><j><i id=\"x2\" n=\"2\" v=\"b\"><c>y</c></i></j><k><j><i n=\"3\"/></j></k></r>", Out("<JI/><JI/>\n")),
            ("p3-unprefixed-name", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:q=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><I/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r><r xmlns:p=\"urn:p\"><i/><p:i/><j xmlns=\"urn:p\"><i/></j><!--c--><?pi x?></r>", Out("<I xmlns:q=\"urn:p\"/>\n")),
            ("p3-prefixed-name", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:q=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"q:i\"><QI/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r><r xmlns:p=\"urn:p\"><i/><p:i/><j xmlns=\"urn:p\"><i/></j><!--c--><?pi x?></r>", Out("<QI xmlns:q=\"urn:p\"/><QI xmlns:q=\"urn:p\"/>\n")),
            ("p3-ns-wildcard", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:q=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"q:*\"><QS name=\"{name()}\"/><xsl:apply-templates/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r><r xmlns:p=\"urn:p\"><i/><p:i/><j xmlns=\"urn:p\"><i/></j><!--c--><?pi x?></r>", Out("<QS xmlns:q=\"urn:p\" name=\"p:i\"/><QS xmlns:q=\"urn:p\" name=\"j\"/><QS xmlns:q=\"urn:p\" name=\"i\"/>\n")),
            ("p3-node-dtd", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:q=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"node()\"><N t=\"{name()}\"/><xsl:apply-templates/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r><r xmlns:p=\"urn:p\"><i/><p:i/><j xmlns=\"urn:p\"><i/></j><!--c--><?pi x?></r>", Out("<N xmlns:q=\"urn:p\" t=\"r\"/><N xmlns:q=\"urn:p\" t=\"i\"/><N xmlns:q=\"urn:p\" t=\"p:i\"/><N xmlns:q=\"urn:p\" t=\"j\"/><N xmlns:q=\"urn:p\" t=\"i\"/><N xmlns:q=\"urn:p\" t=\"\"/><N xmlns:q=\"urn:p\" t=\"pi\"/>\n")),
            ("p3-abs-r-dtd", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:q=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"/r\"><R/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r><r xmlns:p=\"urn:p\"><i/><p:i/><j xmlns=\"urn:p\"><i/></j><!--c--><?pi x?></r>", Out("<R xmlns:q=\"urn:p\"/>\n")),
            ("p3-star", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:q=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*\"><S n=\"{name()}\"/><xsl:apply-templates/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r><r xmlns:p=\"urn:p\"><i/><p:i/><j xmlns=\"urn:p\"><i/></j><!--c--><?pi x?></r>", Out("<S xmlns:q=\"urn:p\" n=\"r\"/><S xmlns:q=\"urn:p\" n=\"i\"/><S xmlns:q=\"urn:p\" n=\"p:i\"/><S xmlns:q=\"urn:p\" n=\"j\"/><S xmlns:q=\"urn:p\" n=\"i\"/>\n")),
            ("p3-attr-unprefixed", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:q=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><xsl:apply-templates select=\"@*\"/></xsl:template><xsl:template match=\"@a\"><A/></xsl:template><xsl:template match=\"@*\"><O n=\"{name()}\"/></xsl:template></xsl:stylesheet>", "<!DOCTYPE r><r xmlns:p=\"urn:p\"><i/><p:i/><j xmlns=\"urn:p\"><i/></j><!--c--><?pi x?></r>", Out("")),
            ("p3-attr", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:q=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><xsl:apply-templates select=\"@*\"/></xsl:template><xsl:template match=\"@a\"><A/></xsl:template><xsl:template match=\"@*\"><O n=\"{name()}\"/></xsl:template></xsl:stylesheet>", "<r xmlns:p=\"urn:p\"><i a=\"1\" p:a=\"2\"/></r>", Out("<A xmlns:q=\"urn:p\"/><A xmlns:q=\"urn:p\"/>\n")),
            ("p3-attr-q", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:q=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><xsl:apply-templates select=\"@*\"/></xsl:template><xsl:template match=\"@q:a\"><QA/></xsl:template><xsl:template match=\"@*\"><O n=\"{name()}\"/></xsl:template></xsl:stylesheet>", "<r xmlns:p=\"urn:p\"><i a=\"1\" p:a=\"2\"/></r>", Out("<O xmlns:q=\"urn:p\" n=\"a\"/><QA xmlns:q=\"urn:p\"/>\n")),
        ];
        let mut wrong = Vec::new();
        for (name, xsl, src, want) in cases {
            // SAFETY: `run` owns everything it allocates.
            let got = unsafe { crate::libxml2::xslt::php_run::run(xsl, src) };
            if &got != want {
                wrong.push(format!("{name}: want {want:?}, got {got:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
