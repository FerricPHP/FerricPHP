// Derived from libxml2 2.9.14 xinclude.c (the processing driver), and from libxml2 2.15.3 xinclude.c and xmlIO.c through libxml-rs 0.1.0-alpha.60 src/xml/xinclude/mod.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XInclude processing, as libxml2 2.9.14's xinclude.c does it.
//!
//! [`xinclude_process_tree`] runs upstream's three phases over a tree:
//! the include elements are found and checked (`xmlXIncludeTestNode`,
//! `xmlXIncludeAddNode`: the `parse` value, a fragment in `href` (only
//! allowed under the 2001 namespace, where it becomes the XPointer), local
//! and URL-stack recursion), then each one's resource is loaded
//! (`xmlXIncludeLoadNode`: the local document, a document already loaded, or
//! a new parse whose own includes are processed first; a text resource; else
//! the `xi:fallback`), and finally the results are spliced in
//! (`xmlXIncludeIncludeNode`, keeping `XML_XINCLUDE_START` /
//! `XML_XINCLUDE_END` markers unless `XML_PARSE_NOXINCNODE` is set). Every
//! diagnostic is raised as upstream raises it, in the XInclude domain, and
//! any error makes the result -1.
//!
//! Not ported: `xmlXIncludeMergeEntities` (an included document's entity
//! declarations are not merged into the including document's DTD) and the
//! XPointer range and location-set results, which our XPath does not
//! produce.

use core::ffi::c_void;
use core::ptr;
use std::os::raw::{c_char, c_int};
use std::os::unix::ffi::OsStrExt;

use crate::libxml2::abi::{exports_tree, exports_treedump, exports_uri, exports_xml2};

use crate::libxml2::abi::allocator;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::string::*;
use crate::libxml2::xml::xpointer;

// ═══════════════════════════════════════════════════════════════════════════════
// Constants
// ═══════════════════════════════════════════════════════════════════════════════

/// The XInclude namespace URI.
/// The XInclude namespace URI (upstream `XINCLUDE_NS`, xinclude.h):
/// http://www.w3.org/2003/XInclude. The 2001 draft URI is accepted as a
/// legacy alias (`XINCLUDE_OLD_NS`) exactly like upstream xinclude.c.
const XINCLUDE_NS: &[u8] = b"http://www.w3.org/2003/XInclude\0";

/// The legacy XInclude 1.0 draft namespace URI (upstream `XINCLUDE_OLD_NS`).
const XINCLUDE_OLD_NS: &[u8] = b"http://www.w3.org/2001/XInclude\0";

/// The XInclude local element name.
const XINCLUDE_INCLUDE: &[u8] = b"include\0";

/// The fallback element local name.
const XINCLUDE_FALLBACK: &[u8] = b"fallback\0";

/// The `href` attribute name.
const ATTR_HREF: &[u8] = b"href\0";

/// The `parse` attribute name.
const ATTR_PARSE: &[u8] = b"parse\0";

/// The `xpointer` attribute name.
const ATTR_XPOINTER: &[u8] = b"xpointer\0";

/// The `encoding` attribute name.
const ATTR_ENCODING: &[u8] = b"encoding\0";

/// The `accept` attribute name (HTTP Accept header).
#[cfg(test)]
const ATTR_ACCEPT: &[u8] = b"accept\0";

/// The `accept-language` attribute name (HTTP Accept-Language header).
#[cfg(test)]
const ATTR_ACCEPT_LANGUAGE: &[u8] = b"accept-language\0";

// ═══════════════════════════════════════════════════════════════════════════════
// XInclude error codes (libxml2 2.9.14 xmlerror.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// The failure return of the processing functions.
const XINCLUDE_FAILURE: c_int = -1;

const XML_XINCLUDE_RECURSION: c_int = 1600;
const XML_XINCLUDE_PARSE_VALUE: c_int = 1601;
const XML_XINCLUDE_NO_FALLBACK: c_int = 1604;
const XML_XINCLUDE_HREF_URI: c_int = 1605;
const XML_XINCLUDE_TEXT_FRAGMENT: c_int = 1606;
const XML_XINCLUDE_TEXT_DOCUMENT: c_int = 1607;
const XML_XINCLUDE_INVALID_CHAR: c_int = 1608;
const XML_XINCLUDE_BUILD_FAILED: c_int = 1609;
const XML_XINCLUDE_UNKNOWN_ENCODING: c_int = 1610;
const XML_XINCLUDE_MULTIPLE_ROOT: c_int = 1611;
const XML_XINCLUDE_XPTR_FAILED: c_int = 1612;
const XML_XINCLUDE_XPTR_RESULT: c_int = 1613;
const XML_XINCLUDE_INCLUDE_IN_INCLUDE: c_int = 1614;
const XML_XINCLUDE_FALLBACKS_IN_INCLUDE: c_int = 1615;
const XML_XINCLUDE_FALLBACK_NOT_IN_INCLUDE: c_int = 1616;
const XML_XINCLUDE_FRAGMENT_ID: c_int = 1618;

/// Upstream `XINCLUDE_MAX_DEPTH`: the deepest the URL stack may grow.
const XINCLUDE_MAX_DEPTH: usize = 40;

/// The XML namespace, for `xml:base`.
const XML_XML_NAMESPACE: &[u8] = b"http://www.w3.org/XML/1998/namespace\0";

// ═══════════════════════════════════════════════════════════════════════════════
// Public API — Process XInclude nodes in a document
// ═══════════════════════════════════════════════════════════════════════════════

/// Upstream `xmlXIncludeProcess`: process every `<xi:include>` of a
/// document.
///
/// Returns the number of substitutions, 0 when there were none, or -1 when
/// any processing failed.
///
/// # SAFETY
///
/// `doc` must be a valid pointer to a parsed `_xmlDoc`, or NULL.
pub unsafe fn xinclude_process(doc: *mut _xmlDoc) -> c_int {
    unsafe { xinclude_process_flags(doc, 0, ptr::null_mut()) }
}

/// Upstream `xmlXIncludeProcessFlagsData`: process the tree under the
/// document element, with `flags` as the parser options of every included
/// document (`XML_PARSE_NOXINCNODE` also drops the `XML_XINCLUDE_START` /
/// `XML_XINCLUDE_END` markers).
///
/// `private` is the xinclude context's `_private`, passed to every
/// included-document parser context so a consumer's document loader (lxml's
/// `_local_resolver`) resolves through the consumer's own resolver registry.
///
/// # SAFETY
///
/// `doc` must be a valid pointer to a parsed `_xmlDoc`, or NULL. `private` must
/// be NULL or a pointer valid for the consumer's loader callbacks.
pub unsafe fn xinclude_process_flags(
    doc: *mut _xmlDoc,
    flags: c_int,
    private: *mut c_void,
) -> c_int {
    if doc.is_null() {
        return XINCLUDE_FAILURE;
    }
    let tree = unsafe { find_root_element(doc) };
    if tree.is_null() {
        return XINCLUDE_FAILURE;
    }
    unsafe { xinclude_process_tree(tree, flags, private, XIncludeBase::DocUrl) }
}

/// Where the processing of a tree starts its base URI from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum XIncludeBase {
    /// The document's URL (`xmlXIncludeProcessTreeFlagsData`).
    DocUrl,
    /// The tree's base (`xmlXIncludeProcessTreeFlags`).
    Node,
    /// None (`xmlXIncludeProcessNode` on a new context).
    Unset,
}

/// Upstream `xmlXIncludeProcessTreeFlagsData`, `xmlXIncludeProcessTreeFlags`
/// and `xmlXIncludeProcessNode`, told apart by `base`: process the includes
/// in `tree`.
///
/// # SAFETY
///
/// `tree` must be NULL or a live node of a live document; `private` as for
/// [`xinclude_process_flags`].
pub unsafe fn xinclude_process_tree(
    tree: *mut _xmlNode,
    flags: c_int,
    private: *mut c_void,
    base: XIncludeBase,
) -> c_int {
    if tree.is_null()
        || unsafe { (*tree).type_ } == XML_NAMESPACE_DECL as c_int
        || unsafe { (*tree).doc }.is_null()
    {
        return XINCLUDE_FAILURE;
    }
    let doc = unsafe { (*tree).doc };
    let mut ctxt = XIncludeCtxt::new(doc, flags, private);
    ctxt.base = match base {
        XIncludeBase::DocUrl => {
            let url = unsafe { (*doc).URL };
            if url.is_null() {
                ptr::null_mut()
            } else {
                unsafe { exports_xml2::xmlStrdup(url) }
            }
        }
        XIncludeBase::Node => unsafe { exports_tree::xmlNodeGetBase(doc, tree) },
        XIncludeBase::Unset => ptr::null_mut(),
    };
    let mut urls = Vec::new();
    let mut ret = unsafe { do_process(&mut ctxt, &mut urls, doc, tree, false) };
    if ret >= 0 && ctxt.nb_errors > 0 {
        ret = XINCLUDE_FAILURE;
    }
    ret
}

// ═══════════════════════════════════════════════════════════════════════════════
// The processing context
// ═══════════════════════════════════════════════════════════════════════════════

/// One `xi:include` element being processed (upstream `xmlXIncludeRef`).
struct IncludeRef {
    /// The resource's URL without its fragment (`URI`).
    uri: Vec<u8>,
    /// The XPointer selecting the included part (`fragment`).
    fragment: Option<Vec<u8>>,
    /// The `xi:include` element (`ref`).
    node: *mut _xmlNode,
    /// The loaded document, kept while a later reference reuses it (`doc`).
    doc: *mut _xmlDoc,
    /// `parse="xml"` rather than `parse="text"` (`xml`).
    xml: bool,
    /// The references sharing `doc` (`count`).
    count: c_int,
    /// The replacement node list (`inc`).
    inc: *mut _xmlNode,
    /// The fallback was used (`fallback`).
    fallback: bool,
    /// The fallback was empty (`emptyFb`).
    empty_fb: bool,
}

/// Upstream `xmlXIncludeCtxt`.
struct XIncludeCtxt {
    /// The document being processed (`doc`).
    doc: *mut _xmlDoc,
    /// The URL and loaded document of the references of the contexts this one
    /// recurses from (upstream copies them into `incTab` below `incBase`).
    inherited: Vec<(Vec<u8>, *mut _xmlDoc)>,
    /// This context's references (`incTab` from `incBase`).
    refs: Vec<IncludeRef>,
    /// Text resources already read, by URL (`txturlTab`, `txtTab`).
    txts: Vec<(Vec<u8>, Vec<u8>)>,
    /// The current base URI, owned (`base`).
    base: *mut xmlChar,
    /// The 2001 namespace was seen (`legacy`).
    legacy: bool,
    /// Errors raised on this context (`nbErrors`).
    nb_errors: c_int,
    /// Parser options for included documents (`parseFlags`).
    parse_flags: c_int,
    /// The consumer's data for its loaders (`_private`).
    private: *mut c_void,
}

impl XIncludeCtxt {
    /// Upstream `xmlXIncludeNewContext` plus `xmlXIncludeSetFlags`.
    fn new(doc: *mut _xmlDoc, parse_flags: c_int, private: *mut c_void) -> Self {
        Self {
            doc,
            inherited: Vec::new(),
            refs: Vec::new(),
            txts: Vec::new(),
            base: ptr::null_mut(),
            legacy: false,
            nb_errors: 0,
            parse_flags,
            private,
        }
    }
}

impl Drop for XIncludeCtxt {
    /// Upstream `xmlXIncludeFreeContext` / `xmlXIncludeFreeRef`.
    fn drop(&mut self) {
        for r in &mut self.refs {
            // SAFETY: the context owns each reference's loaded document and
            // replacement list; both are NULL once handed over.
            unsafe {
                if !r.doc.is_null() {
                    exports_xml2::xmlFreeDoc(r.doc);
                }
                if !r.inc.is_null() {
                    exports_xml2::xmlFreeNodeList(r.inc);
                }
            }
        }
        if !self.base.is_null() {
            // SAFETY: the context owns its base string.
            unsafe { allocator::xmlFreeImpl(self.base.cast()) };
        }
    }
}

/// `value` with a NUL terminator, for the C entry points.
fn nul_terminated(value: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(value.len() + 1);
    v.extend_from_slice(value);
    v.push(0);
    v
}

/// The bytes of an owned libxml2 string, which is freed.
unsafe fn take_xml_string(s: *mut xmlChar) -> Option<Vec<u8>> {
    if s.is_null() {
        return None;
    }
    let v = unsafe { xmlstr_to_bytes(s) }.to_vec();
    allocator::xmlFreeImpl(s.cast());
    Some(v)
}

/// The document's URL, if it has one.
unsafe fn doc_url<'a>(doc: *mut _xmlDoc) -> Option<&'a [u8]> {
    if doc.is_null() || unsafe { (*doc).URL }.is_null() {
        None
    } else {
        Some(unsafe { xmlstr_to_bytes((*doc).URL) })
    }
}

/// Upstream `xmlXIncludeErr`: raise an XInclude error at `node`, `extra`
/// standing for the message's `%s`.
unsafe fn xinclude_err(
    ctxt: &mut XIncludeCtxt,
    node: *mut _xmlNode,
    code: c_int,
    msg: &str,
    extra: Option<&[u8]>,
) {
    ctxt.nb_errors += 1;
    let mut text = Vec::with_capacity(msg.len() + extra.map_or(0, <[u8]>::len));
    match (msg.find("%s"), extra) {
        (Some(at), Some(extra)) => {
            text.extend_from_slice(&msg.as_bytes()[..at]);
            text.extend_from_slice(extra);
            text.extend_from_slice(&msg.as_bytes()[at + 2..]);
        }
        (Some(at), None) => {
            text.extend_from_slice(&msg.as_bytes()[..at]);
            text.extend_from_slice(b"(null)");
            text.extend_from_slice(&msg.as_bytes()[at + 2..]);
        }
        (None, _) => text.extend_from_slice(msg.as_bytes()),
    }
    let extra_c = extra.map(nul_terminated);
    let str1 = extra_c
        .as_ref()
        .map_or(ptr::null(), |e| e.as_ptr().cast::<c_char>());
    unsafe {
        crate::libxml2::xml::errors::raise_ctxt_error(
            None,
            ptr::null_mut(),
            None,
            ptr::null_mut(),
            ptr::null_mut(),
            node,
            XML_FROM_XINCLUDE,
            code,
            xmlErrorLevel::XML_ERR_ERROR as c_int,
            ptr::null(),
            0,
            str1,
            ptr::null(),
            ptr::null(),
            0,
            0,
            &text,
        );
    }
}

/// Upstream `xmlXIncludeGetProp`: the attribute in the XInclude namespace,
/// else (once the 2001 namespace was seen) in that one, else without one.
unsafe fn xinclude_get_prop(
    ctxt: &XIncludeCtxt,
    cur: *mut _xmlNode,
    name: &[u8],
) -> Option<Vec<u8>> {
    let name = name.as_ptr();
    unsafe {
        let mut ret = exports_xml2::xmlGetNsProp(cur, name, XINCLUDE_NS.as_ptr());
        if ret.is_null() && ctxt.legacy {
            ret = exports_xml2::xmlGetNsProp(cur, name, XINCLUDE_OLD_NS.as_ptr());
        }
        if ret.is_null() {
            ret = exports_xml2::xmlGetProp(cur, name);
        }
        take_xml_string(ret)
    }
}

/// `href` resolved against the base of `cur` (or the document's URL), with
/// upstream's escaping retry; also returns that base, owned (NULL when the
/// node has none).
unsafe fn include_uri(
    ctxt: &XIncludeCtxt,
    cur: *mut _xmlNode,
    href: &[u8],
) -> (Option<Vec<u8>>, *mut xmlChar) {
    let href_c = nul_terminated(href);
    unsafe {
        let base = exports_tree::xmlNodeGetBase(ctxt.doc, cur);
        let mut uri = if base.is_null() {
            exports_uri::xmlBuildURI(href_c.as_ptr().cast(), (*ctxt.doc).URL.cast())
        } else {
            exports_uri::xmlBuildURI(href_c.as_ptr().cast(), base.cast())
        };
        if uri.is_null() {
            // Some escaping may be needed.
            let escbase = exports_uri::xmlURIEscape(base.cast());
            let eschref = exports_uri::xmlURIEscape(href_c.as_ptr().cast());
            uri = exports_uri::xmlBuildURI(eschref.cast(), escbase.cast());
            if !escbase.is_null() {
                allocator::xmlFreeImpl(escbase.cast());
            }
            if !eschref.is_null() {
                allocator::xmlFreeImpl(eschref.cast());
            }
        }
        (take_xml_string(uri), base)
    }
}

/// Whether `node` is an element in one of the XInclude namespaces named
/// `name`.
unsafe fn is_xinclude_named(node: *mut _xmlNode, name: &[u8]) -> bool {
    unsafe {
        !node.is_null()
            && (*node).type_ == XML_ELEMENT_NODE as c_int
            && !(*node).ns.is_null()
            && is_xinclude_ns_uri((*(*node).ns).href)
            && xml_str_equal((*node).name, name.as_ptr())
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// The three phases
// ═══════════════════════════════════════════════════════════════════════════════

/// Upstream `xmlXIncludeDoProcess`: find the includes in `tree` (below it
/// with `skip_root`), load what each refers to, then splice the results in.
/// Returns the number of includes found, or -1.
unsafe fn do_process(
    ctxt: &mut XIncludeCtxt,
    urls: &mut Vec<Vec<u8>>,
    doc: *mut _xmlDoc,
    tree: *mut _xmlNode,
    skip_root: bool,
) -> c_int {
    unsafe {
        if doc.is_null() || tree.is_null() || (*tree).type_ == XML_NAMESPACE_DECL as c_int {
            return XINCLUDE_FAILURE;
        }
        if skip_root && (*tree).children.is_null() {
            return XINCLUDE_FAILURE;
        }
        let pushed = if let Some(url) = doc_url(doc) {
            // Upstream xmlXIncludeURLPush.
            if urls.len() > XINCLUDE_MAX_DEPTH {
                let url = url.to_vec();
                xinclude_err(
                    ctxt,
                    ptr::null_mut(),
                    XML_XINCLUDE_RECURSION,
                    "detected a recursion in %s\n",
                    Some(&url),
                );
                return XINCLUDE_FAILURE;
            }
            urls.push(url.to_vec());
            true
        } else {
            false
        };
        let start = ctxt.refs.len();

        // First phase: look up the include elements.
        let mut cur = if skip_root { (*tree).children } else { tree };
        loop {
            if test_node(ctxt, cur) {
                add_node(ctxt, urls, cur);
            } else if !(*cur).children.is_null()
                && ((*cur).type_ == XML_DOCUMENT_NODE as c_int
                    || (*cur).type_ == XML_ELEMENT_NODE as c_int)
            {
                cur = (*cur).children;
                continue;
            }
            loop {
                if cur == tree {
                    break;
                }
                if !(*cur).next.is_null() {
                    cur = (*cur).next;
                    break;
                }
                cur = (*cur).parent;
                if cur.is_null() {
                    break;
                }
            }
            if cur.is_null() || cur == tree {
                break;
            }
        }

        // Second phase: collect the infoset fragments.
        let mut ret: c_int = 0;
        for nr in start..ctxt.refs.len() {
            load_node(ctxt, urls, nr);
            ret += 1;
        }

        // Third phase: extend the original document infoset.
        for nr in 0..ctxt.refs.len() {
            if !ctxt.refs[nr].inc.is_null() || ctxt.refs[nr].empty_fb {
                include_node(ctxt, nr);
            }
        }

        if pushed {
            urls.pop();
        }
        ret
    }
}

/// Upstream `xmlXIncludeTestNode`: whether `node` is an include element to
/// process, reporting misplaced XInclude elements.
unsafe fn test_node(ctxt: &mut XIncludeCtxt, node: *mut _xmlNode) -> bool {
    unsafe {
        if node.is_null()
            || (*node).type_ != XML_ELEMENT_NODE as c_int
            || (*node).ns.is_null()
            || !is_xinclude_ns_uri((*(*node).ns).href)
        {
            return false;
        }
        if xml_str_equal((*(*node).ns).href, XINCLUDE_OLD_NS.as_ptr()) {
            ctxt.legacy = true;
        }
        if xml_str_equal((*node).name, XINCLUDE_INCLUDE.as_ptr()) {
            let mut child = (*node).children;
            let mut nb_fallback = 0;
            while !child.is_null() {
                if is_xinclude_named(child, XINCLUDE_INCLUDE) {
                    xinclude_err(
                        ctxt,
                        node,
                        XML_XINCLUDE_INCLUDE_IN_INCLUDE,
                        "%s has an 'include' child\n",
                        Some(b"include"),
                    );
                    return false;
                }
                if is_xinclude_named(child, XINCLUDE_FALLBACK) {
                    nb_fallback += 1;
                }
                child = (*child).next;
            }
            if nb_fallback > 1 {
                xinclude_err(
                    ctxt,
                    node,
                    XML_XINCLUDE_FALLBACKS_IN_INCLUDE,
                    "%s has multiple fallback children\n",
                    Some(b"include"),
                );
                return false;
            }
            return true;
        }
        if xml_str_equal((*node).name, XINCLUDE_FALLBACK.as_ptr())
            && !is_xinclude_named((*node).parent, XINCLUDE_INCLUDE)
        {
            xinclude_err(
                ctxt,
                node,
                XML_XINCLUDE_FALLBACK_NOT_IN_INCLUDE,
                "%s is not the child of an 'include'\n",
                Some(b"fallback"),
            );
        }
        false
    }
}

/// Upstream `xmlXIncludeAddNode`: check an include element and add it to the
/// context.
unsafe fn add_node(ctxt: &mut XIncludeCtxt, urls: &[Vec<u8>], cur: *mut _xmlNode) -> c_int {
    unsafe {
        let href = xinclude_get_prop(ctxt, cur, ATTR_HREF).unwrap_or_default();
        let mut xml = true;
        if let Some(parse) = xinclude_get_prop(ctxt, cur, ATTR_PARSE) {
            if parse == b"xml" {
                xml = true;
            } else if parse == b"text" {
                xml = false;
            } else {
                xinclude_err(
                    ctxt,
                    cur,
                    XML_XINCLUDE_PARSE_VALUE,
                    "invalid value %s for 'parse'\n",
                    Some(&parse),
                );
                return XINCLUDE_FAILURE;
            }
        }
        let (uri, base) = include_uri(ctxt, cur, &href);
        if !base.is_null() {
            allocator::xmlFreeImpl(base.cast());
        }
        let Some(uri) = uri else {
            xinclude_err(ctxt, cur, XML_XINCLUDE_HREF_URI, "failed build URL\n", None);
            return XINCLUDE_FAILURE;
        };
        let mut fragment = xinclude_get_prop(ctxt, cur, ATTR_XPOINTER);

        // Check the URL and remove any fragment identifier.
        let Some(mut parsed) = crate::port::uri::parse_uri(&uri) else {
            xinclude_err(
                ctxt,
                cur,
                XML_XINCLUDE_HREF_URI,
                "invalid value URI %s\n",
                Some(&uri),
            );
            return XINCLUDE_FAILURE;
        };
        if let Some(uri_fragment) = parsed.fragment.take() {
            if !ctxt.legacy {
                xinclude_err(
                    ctxt,
                    cur,
                    XML_XINCLUDE_FRAGMENT_ID,
                    "Invalid fragment identifier in URI %s use the xpointer attribute\n",
                    Some(&uri),
                );
                return XINCLUDE_FAILURE;
            }
            if fragment.is_none() {
                fragment = Some(uri_fragment);
            }
        }
        let Some(url) = crate::port::uri::save_uri(&parsed) else {
            xinclude_err(
                ctxt,
                cur,
                XML_XINCLUDE_HREF_URI,
                "invalid value URI %s\n",
                Some(&uri),
            );
            return XINCLUDE_FAILURE;
        };

        let local = doc_url(ctxt.doc) == Some(url.as_slice());
        // A local XML include needs a fragment.
        if local && xml && fragment.as_ref().is_none_or(Vec::is_empty) {
            xinclude_err(
                ctxt,
                cur,
                XML_XINCLUDE_RECURSION,
                "detected a local recursion with no xpointer in %s\n",
                Some(&url),
            );
            return XINCLUDE_FAILURE;
        }
        // Check the URL against the stack for recursions.
        if !local && xml && urls.iter().any(|u| *u == url) {
            xinclude_err(
                ctxt,
                cur,
                XML_XINCLUDE_RECURSION,
                "detected a recursion in %s\n",
                Some(&url),
            );
            return XINCLUDE_FAILURE;
        }
        ctxt.refs.push(IncludeRef {
            uri: url,
            fragment,
            node: cur,
            doc: ptr::null_mut(),
            xml,
            count: 1,
            inc: ptr::null_mut(),
            fallback: false,
            empty_fb: false,
        });
        0
    }
}

/// Upstream `xmlXIncludeLoadNode`: load what include `nr` refers to, or its
/// fallback.
unsafe fn load_node(ctxt: &mut XIncludeCtxt, urls: &mut Vec<Vec<u8>>, nr: usize) -> c_int {
    unsafe {
        let cur = ctxt.refs[nr].node;
        if cur.is_null() {
            return XINCLUDE_FAILURE;
        }
        let href = xinclude_get_prop(ctxt, cur, ATTR_HREF).unwrap_or_default();
        let xml = ctxt.refs[nr].xml;
        let (uri, base) = include_uri(ctxt, cur, &href);
        let Some(uri) = uri else {
            xinclude_err(ctxt, cur, XML_XINCLUDE_HREF_URI, "failed build URL\n", None);
            if !base.is_null() {
                allocator::xmlFreeImpl(base.cast());
            }
            return XINCLUDE_FAILURE;
        };

        // Save the base for this include (saving the current one).
        let old_base = core::mem::replace(&mut ctxt.base, base);
        let mut ret = if xml {
            load_doc(ctxt, urls, &uri, nr)
        } else {
            load_txt(ctxt, &uri, nr)
        };
        // Restore the original base before checking for a fallback.
        let base = core::mem::replace(&mut ctxt.base, old_base);
        if !base.is_null() {
            allocator::xmlFreeImpl(base.cast());
        }

        if ret < 0 {
            // Time to try a fallback if available.
            let mut child = (*cur).children;
            while !child.is_null() {
                if is_xinclude_named(child, XINCLUDE_FALLBACK) {
                    ret = load_fallback(ctxt, child, nr);
                    break;
                }
                child = (*child).next;
            }
        }
        if ret < 0 {
            xinclude_err(
                ctxt,
                cur,
                XML_XINCLUDE_NO_FALLBACK,
                "could not load %s, and no fallback was found\n",
                Some(&uri),
            );
        }
        0
    }
}

/// Upstream `xmlXIncludeLoadDoc`: load the document at `url` (or use the
/// current one) and make the replacement list of include `nr` from it.
unsafe fn load_doc(
    ctxt: &mut XIncludeCtxt,
    urls: &mut Vec<Vec<u8>>,
    url: &[u8],
    nr: usize,
) -> c_int {
    unsafe {
        let node = ctxt.refs[nr].node;
        // Check the URL and remove any fragment identifier.
        let Some(mut parsed) = crate::port::uri::parse_uri(url) else {
            xinclude_err(
                ctxt,
                node,
                XML_XINCLUDE_HREF_URI,
                "invalid value URI %s\n",
                Some(url),
            );
            return XINCLUDE_FAILURE;
        };
        let mut fragment = parsed.fragment.take();
        if let Some(f) = &ctxt.refs[nr].fragment {
            fragment = Some(f.clone());
        }
        let Some(mut url_bytes) = crate::port::uri::save_uri(&parsed) else {
            xinclude_err(
                ctxt,
                node,
                XML_XINCLUDE_HREF_URI,
                "invalid value URI %s\n",
                Some(url),
            );
            return XINCLUDE_FAILURE;
        };

        // References to the local document go through ctxt.doc; a document
        // already loaded for another reference is reused.
        let doc = if url_bytes.is_empty()
            || url_bytes[0] == b'#'
            || doc_url(ctxt.doc) == Some(url_bytes.as_slice())
        {
            ctxt.doc
        } else if let Some(doc) = ctxt
            .inherited
            .iter()
            .map(|(u, d)| (u, *d))
            .chain(ctxt.refs.iter().map(|r| (&r.uri, r.doc)))
            .find(|(u, d)| **u == url_bytes && !d.is_null())
            .map(|(_, d)| d)
        {
            doc
        } else {
            // Make sure the entities are resolved when an XPointer will be
            // evaluated.
            let mut flags = ctxt.parse_flags;
            if fragment.is_some() {
                flags |= XML_PARSE_NOENT as c_int;
            }
            let url_c = nul_terminated(&url_bytes);
            let doc = parse_xml_document(url_c.as_ptr(), flags, ctxt.private);
            if doc.is_null() {
                return XINCLUDE_FAILURE;
            }
            ctxt.refs[nr].doc = doc;
            // The URL may have been mapped elsewhere (a catalog entry).
            if let Some(loaded) = doc_url(doc) {
                if loaded != url_bytes.as_slice() {
                    url_bytes = loaded.to_vec();
                }
            }
            if (nr + 1..ctxt.refs.len()).any(|i| ctxt.refs[i].uri == url_bytes) {
                ctxt.refs[nr].count += 1;
            }
            recurse_doc(ctxt, urls, doc);
            doc
        };

        if let Some(fragment) = fragment {
            // Compute the XPointer expression and copy what it selects.
            let nodes = match xpointer::xptr_eval_for_xinclude(&fragment, doc) {
                xpointer::XPtrOutcome::Failed => {
                    xinclude_err(
                        ctxt,
                        node,
                        XML_XINCLUDE_XPTR_FAILED,
                        "XPointer evaluation failed: #%s\n",
                        Some(&fragment),
                    );
                    return XINCLUDE_FAILURE;
                }
                xpointer::XPtrOutcome::NodeSet(nodes) => nodes,
            };
            if nodes.is_empty() {
                return XINCLUDE_FAILURE;
            }
            let mut kept = Vec::with_capacity(nodes.len());
            for n in nodes {
                let t = (*n).type_;
                if t == XML_ATTRIBUTE_NODE as c_int {
                    xinclude_err(
                        ctxt,
                        node,
                        XML_XINCLUDE_XPTR_RESULT,
                        "XPointer selects an attribute: #%s\n",
                        Some(&fragment),
                    );
                } else if t == XML_NAMESPACE_DECL as c_int {
                    xinclude_err(
                        ctxt,
                        node,
                        XML_XINCLUDE_XPTR_RESULT,
                        "XPointer selects a namespace: #%s\n",
                        Some(&fragment),
                    );
                } else if t == XML_DOCUMENT_TYPE_NODE as c_int
                    || t == XML_DOCUMENT_FRAG_NODE as c_int
                    || t == XML_NOTATION_NODE as c_int
                    || t == XML_DTD_NODE as c_int
                    || t == XML_ELEMENT_DECL as c_int
                    || t == XML_ATTRIBUTE_DECL as c_int
                    || t == XML_ENTITY_DECL as c_int
                    || t == XML_XINCLUDE_START as c_int
                    || t == XML_XINCLUDE_END as c_int
                {
                    xinclude_err(
                        ctxt,
                        node,
                        XML_XINCLUDE_XPTR_RESULT,
                        "XPointer selects unexpected nodes: #%s\n",
                        Some(&fragment),
                    );
                } else {
                    kept.push(n);
                }
            }
            ctxt.refs[nr].inc = copy_xpointer(ctxt.doc, &kept);
        } else {
            // The top children list is the replacement copy.
            ctxt.refs[nr].inc = copy_node_list(ctxt.doc, (*doc).children);
        }

        // Do the xml:base fixup if needed.
        if !doc.is_null()
            && ctxt.parse_flags & XML_PARSE_NOBASEFIX as c_int == 0
            && (*doc).parseFlags & XML_PARSE_NOBASEFIX as c_int == 0
        {
            base_fixup(ctxt, nr, &url_bytes);
        }
        let r = &mut ctxt.refs[nr];
        if !r.doc.is_null() && r.count <= 1 {
            exports_xml2::xmlFreeDoc(r.doc);
            r.doc = ptr::null_mut();
        }
        0
    }
}

/// The `xml:base` fixup of upstream `xmlXIncludeLoadDoc`: the top elements of
/// include `nr`'s replacement get a base relative to the including node's.
unsafe fn base_fixup(ctxt: &mut XIncludeCtxt, nr: usize, url: &[u8]) {
    unsafe {
        let node = ctxt.refs[nr].node;
        let mut base =
            exports_xml2::xmlGetNsProp(node, c"base".as_ptr().cast(), XML_XML_NAMESPACE.as_ptr());
        if base.is_null() {
            // No xml:base on the xinclude node, so check whether the URI
            // base differs from (is relative to) the context base.
            let url_c = nul_terminated(url);
            let cur_base =
                exports_uri::xmlBuildRelativeURI(url_c.as_ptr().cast(), ctxt.base.cast());
            if cur_base.is_null() {
                xinclude_err(
                    ctxt,
                    node,
                    XML_XINCLUDE_HREF_URI,
                    "trying to build relative URI from %s\n",
                    Some(url),
                );
            } else if xmlstr_to_bytes(cur_base).contains(&b'/') {
                base = cur_base;
            } else {
                // Without a slash it is not relative.
                allocator::xmlFreeImpl(cur_base.cast());
            }
        }
        if base.is_null() {
            return;
        }
        let mut n = ctxt.refs[nr].inc;
        while !n.is_null() {
            if (*n).type_ == XML_ELEMENT_NODE as c_int {
                let cur_base = exports_tree::xmlNodeGetBase((*n).doc, n);
                if cur_base.is_null() {
                    exports_tree::xmlNodeSetBase(n, base);
                } else {
                    if xml_str_equal(cur_base, (*(*n).doc).URL) {
                        exports_tree::xmlNodeSetBase(n, base);
                    } else {
                        // The element has its own xml:base: rebuild it.
                        let xml_base = exports_xml2::xmlGetNsProp(
                            n,
                            c"base".as_ptr().cast(),
                            XML_XML_NAMESPACE.as_ptr(),
                        );
                        if let Some(xml_base) = take_xml_string(xml_base) {
                            let xml_base_c = nul_terminated(&xml_base);
                            let rel_base =
                                exports_uri::xmlBuildURI(xml_base_c.as_ptr().cast(), base.cast());
                            if rel_base.is_null() {
                                xinclude_err(
                                    ctxt,
                                    node,
                                    XML_XINCLUDE_HREF_URI,
                                    "trying to rebuild base from %s\n",
                                    Some(&xml_base),
                                );
                            } else {
                                exports_tree::xmlNodeSetBase(n, rel_base);
                                allocator::xmlFreeImpl(rel_base.cast());
                            }
                        }
                    }
                    allocator::xmlFreeImpl(cur_base.cast());
                }
            }
            n = (*n).next;
        }
        allocator::xmlFreeImpl(base.cast());
    }
}

/// Upstream `xmlXIncludeRecurseDoc`: process the includes of a loaded
/// document, in a context that knows the documents loaded so far.
unsafe fn recurse_doc(ctxt: &mut XIncludeCtxt, urls: &mut Vec<Vec<u8>>, doc: *mut _xmlDoc) {
    unsafe {
        let mut newctxt = XIncludeCtxt::new(doc, ctxt.parse_flags, ctxt.private);
        newctxt.inherited = ctxt
            .inherited
            .iter()
            .cloned()
            .chain(ctxt.refs.iter().map(|r| (r.uri.clone(), r.doc)))
            .collect();
        if !ctxt.base.is_null() {
            newctxt.base = exports_xml2::xmlStrdup(ctxt.base);
        }
        let root = find_root_element(doc);
        if !root.is_null() {
            do_process(&mut newctxt, urls, doc, root, false);
        }
    }
}

/// Upstream `xmlXIncludeLoadTxt`: read the text resource at `url` into a text
/// node for include `nr`.
unsafe fn load_txt(ctxt: &mut XIncludeCtxt, url: &[u8], nr: usize) -> c_int {
    unsafe {
        let node = ctxt.refs[nr].node;
        // Don't read from stdin.
        let url: &[u8] = if url == b"-" { b"./-" } else { url };
        let Some(mut parsed) = crate::port::uri::parse_uri(url) else {
            xinclude_err(
                ctxt,
                node,
                XML_XINCLUDE_HREF_URI,
                "invalid value URI %s\n",
                Some(url),
            );
            return XINCLUDE_FAILURE;
        };
        if let Some(fragment) = parsed.fragment.take() {
            xinclude_err(
                ctxt,
                node,
                XML_XINCLUDE_TEXT_FRAGMENT,
                "fragment identifier forbidden for text: %s\n",
                Some(&fragment),
            );
            return XINCLUDE_FAILURE;
        }
        let Some(url_bytes) = crate::port::uri::save_uri(&parsed) else {
            xinclude_err(
                ctxt,
                node,
                XML_XINCLUDE_HREF_URI,
                "invalid value URI %s\n",
                Some(url),
            );
            return XINCLUDE_FAILURE;
        };
        if url_bytes.is_empty() {
            xinclude_err(
                ctxt,
                node,
                XML_XINCLUDE_TEXT_DOCUMENT,
                "text serialization of document not available\n",
                None,
            );
            return XINCLUDE_FAILURE;
        }

        // Prevent reading the resource twice.
        let content = if let Some((_, text)) = ctxt.txts.iter().find(|(u, _)| *u == url_bytes) {
            text.clone()
        } else {
            let mut enc = xmlCharEncoding::XML_CHAR_ENCODING_NONE as c_int;
            let encoding = take_xml_string(exports_xml2::xmlGetProp(node, ATTR_ENCODING.as_ptr()));
            if let Some(encoding) = &encoding {
                let encoding_c = nul_terminated(encoding);
                enc = exports_xml2::xmlParseCharEncoding(encoding_c.as_ptr().cast());
                if enc == xmlCharEncoding::XML_CHAR_ENCODING_ERROR as c_int {
                    xinclude_err(
                        ctxt,
                        node,
                        XML_XINCLUDE_UNKNOWN_ENCODING,
                        "encoding %s not supported\n",
                        Some(encoding),
                    );
                    return XINCLUDE_FAILURE;
                }
            }
            let url_c = nul_terminated(&url_bytes);
            let Some(raw) = io_read_bytes(url_c.as_ptr(), ctxt.private) else {
                return XINCLUDE_FAILURE;
            };
            let Some(text) = decode_text(enc, encoding.as_deref(), raw) else {
                xinclude_err(
                    ctxt,
                    node,
                    XML_XINCLUDE_INVALID_CHAR,
                    "%s contains invalid char\n",
                    Some(&url_bytes),
                );
                return XINCLUDE_FAILURE;
            };
            let Some(text) = checked_text(text) else {
                xinclude_err(
                    ctxt,
                    node,
                    XML_XINCLUDE_INVALID_CHAR,
                    "%s contains invalid char\n",
                    Some(&url_bytes),
                );
                return XINCLUDE_FAILURE;
            };
            ctxt.txts.push((url_bytes, text.clone()));
            text
        };
        let content_c = nul_terminated(&content);
        ctxt.refs[nr].inc = exports_xml2::xmlNewText(content_c.as_ptr());
        0
    }
}

/// The resource decoded to UTF-8 from the encoding the `encoding`
/// attribute names, `enc` being its number (upstream installs
/// `xmlGetCharEncodingHandler(enc)` on the input buffer: none for UTF-8).
fn decode_text(enc: c_int, name: Option<&[u8]>, raw: Vec<u8>) -> Option<Vec<u8>> {
    match name {
        Some(name)
            if enc != xmlCharEncoding::XML_CHAR_ENCODING_NONE as c_int
                && enc != xmlCharEncoding::XML_CHAR_ENCODING_UTF8 as c_int =>
        {
            crate::libxml2::xml::encoding::decode_whole_buffer_declared(name, &raw).ok()
        }
        _ => Some(raw),
    }
}

/// Upstream `xmlStringCurrentChar(NULL, cur, &len)`: the character at the
/// start of `s` and its length, `(0, 0)` for malformed UTF-8. A multi-byte
/// character outside the XML range is reported, and returned.
fn string_current_char(s: &[u8]) -> (u32, usize) {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let c = at(0);
    if c & 0x80 == 0 {
        return (u32::from(c), 1);
    }
    let cont = |i: usize| at(i) & 0xc0 == 0x80;
    let byte = |i: usize| u32::from(at(i));
    if !cont(1) {
        return (0, 0);
    }
    let (val, len) = if c & 0xe0 == 0xe0 {
        if !cont(2) {
            return (0, 0);
        }
        if c & 0xf0 == 0xf0 {
            if c & 0xf8 != 0xf0 || !cont(3) {
                return (0, 0);
            }
            (
                (byte(0) & 0x7) << 18
                    | (byte(1) & 0x3f) << 12
                    | (byte(2) & 0x3f) << 6
                    | byte(3) & 0x3f,
                4,
            )
        } else {
            (
                (byte(0) & 0xf) << 12 | (byte(1) & 0x3f) << 6 | byte(2) & 0x3f,
                3,
            )
        }
    } else {
        ((byte(0) & 0x1f) << 6 | byte(1) & 0x3f, 2)
    };
    if !crate::port::chvalid::is_char(val) {
        // xmlErrEncodingInt(NULL, XML_ERR_INVALID_CHAR, ..., val).
        let text = format!("Char 0x{val:X} out of allowed range\n");
        // SAFETY: no context or node; the message is a complete line.
        unsafe {
            crate::libxml2::xml::errors::raise_ctxt_error(
                None,
                ptr::null_mut(),
                None,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                XML_FROM_PARSER,
                XML_ERR_INVALID_CHAR,
                xmlErrorLevel::XML_ERR_FATAL as c_int,
                ptr::null(),
                0,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                c_int::try_from(val).unwrap_or(0),
                0,
                text.as_bytes(),
            );
        }
    }
    (val, len)
}

/// The text with every character checked as upstream's scan does
/// (`IS_CHAR` on each `xmlStringCurrentChar`): None when a character is
/// invalid, except that one within the last three bytes ends the text there
/// (upstream waits for the rest of a split character, and reaches the end).
fn checked_text(mut text: Vec<u8>) -> Option<Vec<u8>> {
    let len = text.len();
    let mut i = 0;
    while i < len {
        let (c, l) = string_current_char(&text[i..]);
        if l == 0 || !crate::port::chvalid::is_char(c) {
            if len - i < 4 {
                text.truncate(i);
                return Some(text);
            }
            return None;
        }
        i += l;
    }
    Some(text)
}

/// Upstream `xmlXIncludeLoadFallback`: the fallback's children (with their
/// own includes processed) become include `nr`'s replacement.
unsafe fn load_fallback(ctxt: &mut XIncludeCtxt, fallback: *mut _xmlNode, nr: usize) -> c_int {
    unsafe {
        if fallback.is_null() || (*fallback).type_ == XML_NAMESPACE_DECL as c_int {
            return XINCLUDE_FAILURE;
        }
        let mut ret = 0;
        if (*fallback).children.is_null() {
            ctxt.refs[nr].inc = ptr::null_mut();
            ctxt.refs[nr].empty_fb = true;
        } else {
            // The fallback may have includes of its own.
            let mut newctxt = XIncludeCtxt::new(ctxt.doc, ctxt.parse_flags, ctxt.private);
            if !ctxt.base.is_null() {
                newctxt.base = exports_xml2::xmlStrdup(ctxt.base);
            }
            let mut urls = Vec::new();
            if do_process(&mut newctxt, &mut urls, ctxt.doc, fallback, true) < 0 {
                ret = XINCLUDE_FAILURE;
            }
            drop(newctxt);
            let inc = exports_treedump::xmlDocCopyNodeList(ctxt.doc, (*fallback).children);
            ctxt.refs[nr].inc = inc;
            if inc.is_null() {
                ctxt.refs[nr].empty_fb = true;
            }
        }
        ctxt.refs[nr].fallback = true;
        ret
    }
}

/// Upstream `xmlXIncludeIncludeNode`: put include `nr`'s replacement where
/// the include element is.
unsafe fn include_node(ctxt: &mut XIncludeCtxt, nr: usize) -> c_int {
    unsafe {
        let mut cur = ctxt.refs[nr].node;
        if cur.is_null() || (*cur).type_ == XML_NAMESPACE_DECL as c_int {
            return XINCLUDE_FAILURE;
        }
        let mut list = core::mem::replace(&mut ctxt.refs[nr].inc, ptr::null_mut());
        ctxt.refs[nr].empty_fb = false;

        // Check against the risk of generating a multi-rooted document.
        if !(*cur).parent.is_null() && (*(*cur).parent).type_ != XML_ELEMENT_NODE as c_int {
            let mut nb_elem = 0;
            let mut tmp = list;
            while !tmp.is_null() {
                if (*tmp).type_ == XML_ELEMENT_NODE as c_int {
                    nb_elem += 1;
                }
                tmp = (*tmp).next;
            }
            if nb_elem > 1 {
                xinclude_err(
                    ctxt,
                    cur,
                    XML_XINCLUDE_MULTIPLE_ROOT,
                    "XInclude error: would result in multiple root nodes\n",
                    None,
                );
                exports_xml2::xmlFreeNodeList(list);
                return XINCLUDE_FAILURE;
            }
        }

        if ctxt.parse_flags & XML_PARSE_NOXINCNODE as c_int != 0 {
            // Add the list of nodes.
            while !list.is_null() {
                let end = list;
                list = (*list).next;
                exports_tree::xmlAddPrevSibling(cur, end);
            }
            exports_xml2::xmlUnlinkNode(cur);
            exports_xml2::xmlFreeNode(cur);
        } else {
            // Make the include element an XInclude start node, and add an
            // end node.
            if ctxt.refs[nr].fallback {
                exports_xml2::xmlUnsetProp(cur, ATTR_HREF.as_ptr());
            }
            (*cur).type_ = XML_XINCLUDE_START as c_int;
            // Remove the fallback children.
            let mut child = (*cur).children;
            while !child.is_null() {
                let next = (*child).next;
                exports_xml2::xmlUnlinkNode(child);
                exports_xml2::xmlFreeNode(child);
                child = next;
            }
            let end = exports_tree::xmlNewDocNode((*cur).doc, (*cur).ns, (*cur).name, ptr::null());
            if end.is_null() {
                xinclude_err(
                    ctxt,
                    ctxt.refs[nr].node,
                    XML_XINCLUDE_BUILD_FAILED,
                    "failed to build node\n",
                    None,
                );
                exports_xml2::xmlFreeNodeList(list);
                return XINCLUDE_FAILURE;
            }
            (*end).type_ = XML_XINCLUDE_END as c_int;
            exports_tree::xmlAddNextSibling(cur, end);
            // Add the list of nodes.
            while !list.is_null() {
                cur = list;
                list = (*list).next;
                exports_tree::xmlAddPrevSibling(end, cur);
            }
        }
        0
    }
}

/// Upstream `xmlXIncludeCopyNode`: a copy of `elem` for `target` (a
/// document stands for its children; a DTD is not copied).
unsafe fn copy_node(target: *mut _xmlDoc, elem: *mut _xmlNode) -> *mut _xmlNode {
    unsafe {
        if target.is_null() || elem.is_null() || (*elem).type_ == XML_DTD_NODE as c_int {
            return ptr::null_mut();
        }
        if (*elem).type_ == XML_DOCUMENT_NODE as c_int {
            copy_node_list(target, (*elem).children)
        } else {
            exports_treedump::xmlDocCopyNode(elem, target, 1)
        }
    }
}

/// Upstream `xmlXIncludeCopyNodeList`.
unsafe fn copy_node_list(target: *mut _xmlDoc, elem: *mut _xmlNode) -> *mut _xmlNode {
    unsafe {
        let mut result: *mut _xmlNode = ptr::null_mut();
        let mut last: *mut _xmlNode = ptr::null_mut();
        let mut cur = elem;
        while !cur.is_null() {
            let res = copy_node(target, cur);
            if !res.is_null() {
                if result.is_null() {
                    result = res;
                } else {
                    (*last).next = res;
                    (*res).prev = last;
                }
                last = res;
            }
            cur = (*cur).next;
        }
        result
    }
}

/// Upstream `xmlXIncludeCopyXPointer` for a node-set: copies of the selected
/// nodes, in order.
unsafe fn copy_xpointer(target: *mut _xmlDoc, nodes: &[*mut _xmlNode]) -> *mut _xmlNode {
    unsafe {
        let mut list: *mut _xmlNode = ptr::null_mut();
        let mut last: *mut _xmlNode = ptr::null_mut();
        for &n in nodes {
            let copy = copy_node(target, n);
            if last.is_null() {
                list = copy;
                last = copy;
            } else {
                exports_tree::xmlAddNextSibling(last, copy);
                if !(*last).next.is_null() {
                    last = (*last).next;
                }
            }
        }
        list
    }
}

/// Read a resource through the loaders, as upstream's
/// `xmlLoadExternalEntity` input does; None when it cannot be read.
///
/// # SAFETY
///
/// `filename` must be a valid null-terminated xmlChar string or NULL.
unsafe fn io_read_bytes(filename: *const xmlChar, private: *mut c_void) -> Option<Vec<u8>> {
    if filename.is_null() {
        return None;
    }

    // Convert xmlChar* to C string for IO functions.
    let c_filename = std::ffi::CString::new(unsafe { xmlstr_to_bytes(filename) }).ok()?;

    // UPSTREAM-PARITY (xmlIO.c xmlLoadResource -> xmlCurrentExternalEntityLoader):
    // the registered external entity loader goes FIRST, so a consumer resolver
    // (lxml's `xmlSetExternalEntityLoader` document loader, active around
    // XInclude processing) supplies the included resource. Without a custom
    // loader this routes to the default loader, which itself consults the php
    // streams create-filename hook.
    if let Some(data) = crate::libxml2::abi::exports_parser::load_external_entity_bytes(
        c_filename.as_ptr(),
        private,
    ) {
        return Some(data);
    }

    // UPSTREAM-PARITY (xmlIO.c xmlParserInputBufferCreateFilename + the
    // consumer's xmlParserInputBufferCreateFilenameDefault hook): a registered
    // create-filename loader (php's VCWD-aware stream loader) is consulted
    // FIRST. This is REQUIRED under ZTS php, where chdir() is virtualized
    // per-thread and a raw relative libc open resolves against the process's
    // real (startup) directory. The slot is read through the R-000177
    // cross-DSO bridge so the whole-archive libxslt facade's private core copy
    // observes the loader php installed through the core DSO's exported
    // setter.
    if let Ok(data) =
        crate::libxml2::abi::exports_parser::call_loader_materialize(c_filename.as_ptr())
    {
        return Some(data);
    }

    // UPSTREAM-PARITY (xmlIO.c xmlParserInputBufferCreateFilename): a URI
    // accepted by a registered input callback pair (xmlRegisterInputCallbacks)
    // is read through that pair instead of the file path — XInclude hrefs
    // like "sql:..." (io1.c) route here.
    if let Some(data) =
        crate::libxml2::abi::exports_parser::read_uri_via_input_callbacks(c_filename.as_ptr())
    {
        return Some(data);
    }

    let path_bytes = crate::libxml2::xml::uri::convert_uri_to_path(c_filename.to_bytes())
        .unwrap_or_else(|| c_filename.to_bytes().to_vec());
    let path = std::ffi::OsStr::from_bytes(&path_bytes);
    std::fs::read(path).ok()
}

/// Parse an XML document from a file.
///
/// Returns a pointer to the parsed document, or NULL on failure.
///
/// # SAFETY
///
/// `filename` must be a valid null-terminated xmlChar string or NULL.
/// `private` must be NULL or a pointer valid for consumer loader callbacks.
unsafe fn parse_xml_document(
    filename: *const xmlChar,
    flags: c_int,
    private: *mut c_void,
) -> *mut _xmlDoc {
    if filename.is_null() {
        return ptr::null_mut();
    }

    // UPSTREAM-PARITY (xinclude.c xmlXIncludeParseFile): the include is parsed
    // through a FRESH parser context whose `_private` is the xinclude
    // context's `_private` (lxml's `_ParserContext`), so the consumer's
    // document loader (`xmlSetExternalEntityLoader`) resolves the include; the
    // document parser's options are applied, always with XML_PARSE_DTDLOAD so
    // ID attributes declared in external DTDs are detected.
    let pctxt = unsafe { crate::libxml2::abi::exports_parser::xmlNewParserCtxt() };
    if pctxt.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        (*pctxt)._private = private;
    }
    let options = flags | (crate::libxml2::abi::types::XML_PARSE_DTDLOAD as c_int);

    // Read the content through the external entity loader with `pctxt` so the
    // resolver sees its own context.
    let Some(content) = (unsafe { io_read_bytes(filename, private) }) else {
        unsafe { crate::libxml2::xml::parser::helpers::free_parser_ctxt(pctxt) };
        return ptr::null_mut();
    };
    let Ok(size) = c_int::try_from(content.len()) else {
        unsafe { crate::libxml2::xml::parser::helpers::free_parser_ctxt(pctxt) };
        return ptr::null_mut();
    };

    // Parse the content as XML with the prepared context (the URL keeps the
    // included document's own base for its relative references).
    let doc = unsafe {
        crate::libxml2::abi::exports_parser::xmlCtxtReadMemory(
            pctxt,
            content.as_ptr().cast(),
            size,
            filename as *const c_char,
            ptr::null(), // encoding
            options,
        )
    };

    unsafe { crate::libxml2::xml::parser::helpers::free_parser_ctxt(pctxt) };

    doc
}

/// Find the root element of a document.
///
/// # SAFETY
///
/// `doc` must be a valid pointer or NULL.
unsafe fn find_root_element(doc: *mut _xmlDoc) -> *mut _xmlNode {
    if doc.is_null() {
        return ptr::null_mut();
    }

    let mut child = unsafe { (*doc).children };
    while !child.is_null() {
        let node_type = unsafe { (*child).type_ };
        if node_type == XML_ELEMENT_NODE as c_int {
            return child;
        }
        child = unsafe { (*child).next };
    }

    ptr::null_mut()
}

/// Set the document pointer on a node and all its descendants.
///
/// # SAFETY
///
/// `node` must be a valid pointer or NULL.
/// `doc` must be a valid pointer to an _xmlDoc or NULL.
unsafe fn set_doc_recursive(node: *mut _xmlNode, doc: *mut _xmlDoc) {
    if node.is_null() {
        return;
    }

    unsafe {
        (*node).doc = doc;
    }

    // Set doc on all children.
    let mut child = unsafe { (*node).children };
    while !child.is_null() {
        unsafe { set_doc_recursive(child, doc) };
        child = unsafe { (*child).next };
    }

    // Set doc on properties.
    let mut prop = unsafe { (*node).properties };
    while !prop.is_null() {
        unsafe {
            (*prop).doc = doc;
            if !(*prop).children.is_null() {
                set_doc_recursive((*prop).children, doc);
            }
        }
        prop = unsafe { (*prop).next };
    }
}

/// Compare two null-terminated xmlChar strings for equality.
///
/// # SAFETY
///
/// Both strings must be null-terminated or NULL.
unsafe fn xml_str_equal(a: *const xmlChar, b: *const xmlChar) -> bool {
    if a.is_null() && b.is_null() {
        return true;
    }
    if a.is_null() || b.is_null() {
        return false;
    }
    unsafe { crate::libxml2::abi::exports_xml2::xmlStrEqual(a, b) != 0 }
}

/// Whether `href` is one of the XInclude namespace URIs — the 2003
/// namespace (upstream `XINCLUDE_NS`) or the 2001 draft (upstream
/// `XINCLUDE_OLD_NS`, honored like xinclude.c).
///
/// # SAFETY
///
/// `href` must be a valid null-terminated xmlChar string.
unsafe fn is_xinclude_ns_uri(href: *const xmlChar) -> bool {
    unsafe {
        xml_str_equal(href, XINCLUDE_NS.as_ptr() as *const xmlChar)
            || xml_str_equal(href, XINCLUDE_OLD_NS.as_ptr() as *const xmlChar)
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libxml2::abi::allocator;
    use crate::libxml2::xml::tree;

    /// Whether `node` is an `xi:include` element (upstream `xmlXIncludeTestNode`'s test).
    unsafe fn is_xinclude_element(node: *mut _xmlNode) -> bool {
        unsafe { is_xinclude_named(node, XINCLUDE_INCLUDE) }
    }

    /// The first `xi:fallback` child of `node`, or NULL.
    unsafe fn find_fallback_child(node: *mut _xmlNode) -> *mut _xmlNode {
        if node.is_null() {
            return ptr::null_mut();
        }
        let mut child = unsafe { (*node).children };
        while !child.is_null() {
            if unsafe { is_xinclude_named(child, XINCLUDE_FALLBACK) } {
                return child;
            }
            child = unsafe { (*child).next };
        }
        ptr::null_mut()
    }

    use std::os::raw::{c_char, c_int};

    // ═══════════════════════════════════════════════════════════════════════════
    // Test helpers
    // ═══════════════════════════════════════════════════════════════════════════

    #[allow(dead_code)]
    /// Create a simple XML document from a string.
    ///
    /// # Safety
    ///
    /// - `xml` must be a byte slice that stays valid for the duration of the
    ///   call; its pointer and length are passed to `xmlReadMemory`, which
    ///   parses the bytes into a new document. The returned document pointer
    ///   is NULL on failure and otherwise must be released by the caller with
    ///   `tree::free_doc`.
    unsafe fn create_doc_from_xml(xml: &[u8]) -> *mut _xmlDoc {
        let doc = unsafe {
            crate::libxml2::abi::exports_xml2::xmlReadMemory(
                xml.as_ptr() as *const c_char,
                xml.len() as c_int,
                ptr::null(),
                ptr::null(),
                0,
            )
        };
        if doc.is_null() {
            return ptr::null_mut();
        }
        doc
    }

    /// Create a simple document with one root element.
    unsafe fn create_simple_doc() -> *mut _xmlDoc {
        let doc = tree::new_doc(ptr::null());
        assert!(!doc.is_null(), "Failed to create doc");

        let root = tree::new_child(
            doc as *mut _xmlNode,
            ptr::null_mut(),
            c"root".as_ptr() as *const xmlChar,
        );
        assert!(!root.is_null(), "Failed to create root");

        doc
    }

    /// Create a namespace on a node.
    unsafe fn create_ns(
        node: *mut _xmlNode,
        prefix: *const xmlChar,
        href: *const xmlChar,
    ) -> *mut _xmlNs {
        // The declaration in scope, else a new one on `node` (xmlNewNs
        // refuses a prefix the node already declares).
        let found = unsafe {
            crate::libxml2::abi::exports_xml2::xmlSearchNsByHref((*node).doc, node, href)
        };
        if found.is_null() {
            tree::new_ns(node, href, prefix)
        } else {
            found
        }
    }

    /// Create a doc with a root and an XInclude namespace.
    unsafe fn create_doc_with_xinclude_ns() -> (*mut _xmlDoc, *mut _xmlNode) {
        let doc = tree::new_doc(ptr::null());
        assert!(!doc.is_null());
        let root = tree::new_child(
            doc as *mut _xmlNode,
            ptr::null_mut(),
            c"root".as_ptr() as *const xmlChar,
        );
        assert!(!root.is_null());
        create_ns(
            root,
            c"xi".as_ptr() as *const xmlChar,
            XINCLUDE_NS.as_ptr() as *const xmlChar,
        );
        (doc, root)
    }

    /// Create an xi:include child element with optional attributes.
    unsafe fn create_include_child(
        parent: *mut _xmlNode,
        href: Option<&[u8]>,
        parse: Option<&[u8]>,
    ) -> *mut _xmlNode {
        let ns = create_ns(
            parent,
            c"xi".as_ptr() as *const xmlChar,
            XINCLUDE_NS.as_ptr() as *const xmlChar,
        );
        let elem = tree::new_child(parent, ns, c"include".as_ptr() as *const xmlChar);
        if let Some(h) = href {
            let h_str = crate::libxml2::xml::string::bytes_to_xmlstr(h);
            tree::set_prop(elem, ATTR_HREF.as_ptr() as *const xmlChar, h_str);
            allocator::xmlFreeImpl(h_str as *mut c_void);
        }
        if let Some(p) = parse {
            let p_str = crate::libxml2::xml::string::bytes_to_xmlstr(p);
            tree::set_prop(elem, ATTR_PARSE.as_ptr() as *const xmlChar, p_str);
            allocator::xmlFreeImpl(p_str as *mut c_void);
        }
        elem
    }

    /// Create an xi:fallback child element.
    unsafe fn create_fallback_child(parent: *mut _xmlNode) -> *mut _xmlNode {
        let ns = create_ns(
            parent,
            c"xi".as_ptr() as *const xmlChar,
            XINCLUDE_NS.as_ptr() as *const xmlChar,
        );
        tree::new_child(parent, ns, c"fallback".as_ptr() as *const xmlChar)
    }
    #[allow(dead_code)]
    /// Find the first element by name in the document.
    ///
    /// # Safety
    ///
    /// - `doc` must be NULL or a pointer to a valid, live `_xmlDoc`; `name`
    ///   must be a NUL-terminated `xmlChar` string that stays readable for the
    ///   whole search. The walk dereferences `(*doc).children` and follows the
    ///   `(*child).next` links, all of which must belong to the live document.
    unsafe fn find_element(doc: *mut _xmlDoc, name: *const xmlChar) -> *mut _xmlNode {
        if doc.is_null() {
            return ptr::null_mut();
        }
        let mut child = unsafe { (*doc).children };
        while !child.is_null() {
            let result = unsafe { find_element_recursive(child, name) };
            if !result.is_null() {
                return result;
            }
            child = unsafe { (*child).next };
        }
        ptr::null_mut()
    }

    #[allow(dead_code)]
    /// Find the first element by name, searching a node subtree.
    ///
    /// # Safety
    ///
    /// - `node` must be NULL or a pointer to a valid, live `_xmlNode` whose
    ///   `children` and `next` links form the subtree to search; `name` must
    ///   be a NUL-terminated `xmlChar` string readable for the duration of the
    ///   call. `n.name` is only compared when non-NULL.
    unsafe fn find_element_recursive(node: *mut _xmlNode, name: *const xmlChar) -> *mut _xmlNode {
        if node.is_null() {
            return ptr::null_mut();
        }
        let n = unsafe { &*node };
        if n.type_ == XML_ELEMENT_NODE as c_int
            && !n.name.is_null()
            && unsafe { xml_str_equal(n.name, name) }
        {
            return node;
        }
        let mut child = n.children;
        while !child.is_null() {
            let result = unsafe { find_element_recursive(child, name) };
            if !result.is_null() {
                return result;
            }
            child = unsafe { (*child).next };
        }
        ptr::null_mut()
    }

    /// Count elements with a given name in the document.
    ///
    /// # Safety
    ///
    /// - `doc` must be NULL or a pointer to a valid, live `_xmlDoc`; `name`
    ///   must be a NUL-terminated `xmlChar` string readable for the duration
    ///   of the walk, which follows `(*doc).children` and `(*child).next`
    ///   links inside the live document.
    unsafe fn count_elements(doc: *mut _xmlDoc, name: *const xmlChar) -> c_int {
        if doc.is_null() {
            return 0;
        }
        let mut count: c_int = 0;
        let mut child = unsafe { (*doc).children };
        while !child.is_null() {
            count += unsafe { count_elements_recursive(child, name) };
            child = unsafe { (*child).next };
        }
        count
    }

    /// Count elements with a given name in a node subtree.
    ///
    /// # Safety
    ///
    /// - `node` must be NULL or a pointer to a valid, live `_xmlNode` whose
    ///   `children` and `next` links form the subtree to walk; `name` must be
    ///   a NUL-terminated `xmlChar` string readable for the duration of the
    ///   call. `n.name` is only compared when non-NULL.
    unsafe fn count_elements_recursive(node: *mut _xmlNode, name: *const xmlChar) -> c_int {
        if node.is_null() {
            return 0;
        }
        let mut count: c_int = 0;
        let n = unsafe { &*node };
        if n.type_ == XML_ELEMENT_NODE as c_int
            && !n.name.is_null()
            && unsafe { xml_str_equal(n.name, name) }
        {
            count += 1;
        }
        let mut child = n.children;
        while !child.is_null() {
            count += unsafe { count_elements_recursive(child, name) };
            child = unsafe { (*child).next };
        }
        count
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Tests
    // ═══════════════════════════════════════════════════════════════════════════

    #[test]
    /// Tests that `is_xinclude_element` recognizes and rejects nodes.
    ///
    /// # Safety
    ///
    /// - `doc` is created by `create_simple_doc`, which asserts non-NULL for
    ///   the document and its root element, and is freed with `tree::free_doc`;
    ///   `(*doc).children` is dereferenced only after the non-NULL assertion,
    ///   and `is_xinclude_element` handles a NULL node argument.
    fn test_is_xinclude_element() {
        unsafe {
            let doc = create_simple_doc();
            assert!(!doc.is_null());
            let root = (*doc).children;
            assert!(!root.is_null());
            assert!(!is_xinclude_element(root));
            assert!(!is_xinclude_element(ptr::null_mut()));
            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that an `xi:include` child is detected through its namespace.
    ///
    /// # Safety
    ///
    /// - `doc` and `root` come from `create_doc_with_xinclude_ns`; `include`
    ///   and `regular` are `tree::new_child` results asserted non-NULL and are
    ///   owned by `doc`, which is freed with `tree::free_doc` at the end;
    ///   `is_xinclude_element` only reads node fields through valid pointers.
    fn test_xinclude_namespace_detection() {
        unsafe {
            let (doc, root) = create_doc_with_xinclude_ns();
            let include = create_include_child(root, Some(b"test.xml"), None);
            assert!(!include.is_null());
            assert!(is_xinclude_element(include), "Should detect xi:include");

            // A regular child should not be detected as xinclude.
            let regular =
                tree::new_child(root, ptr::null_mut(), c"regular".as_ptr() as *const xmlChar);
            assert!(!regular.is_null());
            assert!(!is_xinclude_element(regular), "Regular elem not xinclude");

            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that `find_fallback_child` locates an `xi:fallback` child.
    ///
    /// # Safety
    ///
    /// - `doc`, `root`, `include`, and `fallback` are produced by the test
    ///   helpers and asserted non-NULL; `find_fallback_child` walks the node
    ///   tree through valid child/sibling pointers, and the whole tree is
    ///   freed with `tree::free_doc` before the test ends.
    fn test_find_fallback_child() {
        unsafe {
            let (doc, root) = create_doc_with_xinclude_ns();
            let include = create_include_child(root, None, None);
            assert!(!include.is_null());
            let fallback = create_fallback_child(include);
            assert!(!fallback.is_null());

            let found = find_fallback_child(include);
            assert!(!found.is_null(), "Should find fallback child");

            let no_fallback = find_fallback_child(root);
            assert!(no_fallback.is_null(), "Root should not have fallback");

            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests the NULL handling and equality behavior of `xml_str_equal`.
    ///
    /// # Safety
    ///
    /// - The `c"..."` literals are NUL-terminated `'static` byte buffers;
    ///   `xml_str_equal` returns early when either argument is NULL and only
    ///   calls `xmlStrEqual` when both pointers are non-NULL and point to
    ///   readable NUL-terminated strings.
    fn test_xml_str_equal() {
        unsafe {
            assert!(xml_str_equal(
                c"hello".as_ptr() as *const xmlChar,
                c"hello".as_ptr() as *const xmlChar,
            ));
            assert!(!xml_str_equal(
                c"hello".as_ptr() as *const xmlChar,
                c"world".as_ptr() as *const xmlChar,
            ));
            assert!(!xml_str_equal(
                ptr::null(),
                c"hello".as_ptr() as *const xmlChar
            ));
            assert!(!xml_str_equal(
                c"hello".as_ptr() as *const xmlChar,
                ptr::null()
            ));
            assert!(xml_str_equal(ptr::null(), ptr::null()));
        }
    }

    #[test]
    /// Tests that `xinclude_process` fails cleanly on a NULL document.
    ///
    /// # Safety
    ///
    /// - `xinclude_process` checks `doc` for NULL and returns
    ///   `XINCLUDE_FAILURE` without dereferencing it.
    fn test_xinclude_process_null_doc() {
        unsafe {
            assert_eq!(xinclude_process(ptr::null_mut()), XINCLUDE_FAILURE);
        }
    }

    #[test]
    /// Tests that a document without includes processes successfully.
    ///
    /// # Safety
    ///
    /// - `doc` is created by `create_simple_doc` and stays valid until
    ///   `tree::free_doc`, so the internal tree walks of `xinclude_process`
    ///   only touch live nodes.
    fn test_xinclude_process_no_includes() {
        unsafe {
            let doc = create_simple_doc();
            assert_eq!(xinclude_process(doc), 0);
            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that an include referencing a missing file is handled gracefully.
    ///
    /// # Safety
    ///
    /// - `doc` and `root` come from `create_doc_with_xinclude_ns`, and the
    ///   include child is created by `create_include_child`; the document tree
    ///   stays intact until `tree::free_doc`, so `xinclude_process` only
    ///   dereferences live nodes.
    fn test_xinclude_process_with_includes() {
        unsafe {
            // Create doc with xi:include that references a nonexistent file.
            let (doc, root) = create_doc_with_xinclude_ns();
            create_include_child(root, Some(b"nonexistent.xml"), None);
            // libxml2 2.9.14: "could not load ..., and no fallback was
            // found", an error, so -1.
            let result = xinclude_process(doc);
            assert_eq!(result, -1, "A missing file without a fallback");
            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that fallback content is kept when the include target is missing.
    ///
    /// # Safety
    ///
    /// - All nodes are created by the tree helpers and belong to `doc`, which
    ///   is freed with `tree::free_doc` at the end; `count_elements` and
    ///   `xinclude_process` walk only live, linked nodes that were asserted
    ///   non-NULL when created.
    fn test_xinclude_fallback_content() {
        unsafe {
            let (doc, root) = create_doc_with_xinclude_ns();
            let include = create_include_child(root, Some(b"nonexistent.xml"), None);
            let fb = create_fallback_child(include);
            // Add a child to fallback
            let fb_child = tree::new_child(
                fb,
                ptr::null_mut(),
                c"fallback-elem".as_ptr() as *const xmlChar,
            );
            assert!(!fb_child.is_null());

            let before = count_elements(doc, c"fallback-elem".as_ptr() as *const xmlChar);
            assert!(before > 0, "Should have fallback-elem before processing");

            let result = xinclude_process(doc);
            assert!(result >= 0, "Should handle fallback: {}", result);
            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that a self-referencing include does not crash the processor.
    ///
    /// # Safety
    ///
    /// - `doc` and `root` come from `create_doc_with_xinclude_ns`; the include
    ///   child is attached to `root` and owned by `doc`, which is freed after
    ///   `xinclude_process` returns, so all pointer dereferences target live
    ///   nodes.
    fn test_xinclude_circular_reference_detection() {
        unsafe {
            let (doc, root) = create_doc_with_xinclude_ns();
            create_include_child(root, Some(b"self-ref.xml"), None);
            // The file does not exist: an error without a fallback, so -1.
            let result = xinclude_process(doc);
            assert_eq!(result, -1, "A missing file without a fallback");
            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that the `parse` attribute is stored and include children are
    /// counted.
    ///
    /// # Safety
    ///
    /// - `doc` and `root` come from `create_doc_with_xinclude_ns`; the loop
    ///   dereferences `(*root).children` and follows `(*child).next`, all of
    ///   which are nodes owned by `doc` and freed with `tree::free_doc`.
    fn test_xinclude_parse_attribute_detection() {
        unsafe {
            let (doc, root) = create_doc_with_xinclude_ns();
            create_include_child(root, Some(b"test.xml"), Some(b"xml"));
            create_include_child(root, Some(b"test.txt"), Some(b"text"));
            create_include_child(root, Some(b"default.xml"), None);

            // Count include elements by iterating children.
            let mut count = 0;
            let mut child = (*root).children;
            while !child.is_null() {
                if is_xinclude_element(child) {
                    count += 1;
                }
                child = (*child).next;
            }
            assert_eq!(count, 3, "Should have 3 include elements");
            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests both `xinclude_process` and `xinclude_process_flags`.
    ///
    /// # Safety
    ///
    /// - `doc` is created by `create_simple_doc` and freed with `tree::free_doc`
    ///   after both calls, so every dereference inside the processor touches a
    ///   live document.
    fn test_xinclude_process_functions() {
        unsafe {
            let doc = create_simple_doc();
            let r1 = xinclude_process(doc);
            assert!(r1 >= 0);
            let r2 = xinclude_process_flags(doc, 0, ptr::null_mut());
            assert!(r2 >= 0);
            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests an include with no href and a fallback child in a document
    /// without a URL.
    ///
    /// # Safety
    ///
    /// - `doc`, `root`, `include`, and the fallback child are built by the
    ///   test helpers, asserted non-NULL where used, and owned by `doc`, which
    ///   is freed with `tree::free_doc` after `xinclude_process`.
    fn test_xinclude_process_with_empty_href() {
        unsafe {
            let (doc, root) = create_doc_with_xinclude_ns();
            let include = create_include_child(root, None, None);
            create_fallback_child(include);
            // Without a document URL, libxml2 2.9.14's xmlBuildURI("", NULL)
            // gives NULL: "failed build URL", an error, so -1 (the fallback
            // is for loading failures).
            let result = xinclude_process(doc);
            assert_eq!(result, -1, "Empty href without a base");
            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that `set_doc_recursive` assigns the document pointer to detached
    /// nodes.
    ///
    /// # Safety
    ///
    /// - `doc`, `parent`, and `detached` are `tree` module allocations
    ///   asserted non-NULL; `set_doc_recursive` only writes the `(*node).doc`
    ///   field of valid nodes, and the nodes are released with `tree::free_node`
    ///   and `tree::free_doc` before the test ends.
    fn test_set_doc_recursive() {
        unsafe {
            let doc = tree::new_doc(ptr::null());
            assert!(!doc.is_null());
            let parent = tree::new_child(
                doc as *mut _xmlNode,
                ptr::null_mut(),
                c"parent".as_ptr() as *const xmlChar,
            );
            assert!(!parent.is_null());
            let detached = tree::new_node(ptr::null_mut(), c"detached".as_ptr() as *const xmlChar);
            assert!(!detached.is_null());
            assert!((*detached).doc.is_null());
            set_doc_recursive(detached, doc);
            assert_eq!((*detached).doc, doc);
            tree::free_node(detached);
            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that `find_root_element` returns the document root element.
    ///
    /// # Safety
    ///
    /// - `doc` is created by `create_simple_doc`; `root` is asserted non-NULL
    ///   and dereferenced only while `doc` is alive, and `tree::free_doc`
    ///   releases the whole tree at the end.
    fn test_find_root_element() {
        unsafe {
            let doc = create_simple_doc();
            let root = find_root_element(doc);
            assert!(!root.is_null());
            assert_eq!((*root).type_, XML_ELEMENT_NODE as c_int);
            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that the `xpointer` attribute round-trips through the tree.
    ///
    /// # Safety
    ///
    /// - `include` is created by `create_include_child` and owned by `doc`;
    ///   `xptr_val` is a fresh `bytes_to_xmlstr` allocation freed right after
    ///   `tree::set_prop` copies it; `xptr` from `tree::get_prop` is freed
    ///   with `xmlFreeImpl` after `xmlstr_to_bytes` copies it, and `doc` is
    ///   freed with `tree::free_doc`.
    fn test_xinclude_xpointer_attribute() {
        unsafe {
            let (doc, root) = create_doc_with_xinclude_ns();
            let include = create_include_child(root, Some(b"test.xml"), None);
            let xptr_val = crate::libxml2::xml::string::bytes_to_xmlstr(b"xpointer(//target)");
            tree::set_prop(include, ATTR_XPOINTER.as_ptr() as *const xmlChar, xptr_val);
            allocator::xmlFreeImpl(xptr_val as *mut c_void);

            let xptr = tree::get_prop(include, ATTR_XPOINTER.as_ptr() as *const xmlChar);
            assert!(!xptr.is_null(), "Should have xpointer attribute");
            assert_eq!(xmlstr_to_bytes(xptr), b"xpointer(//target)");
            allocator::xmlFreeImpl(xptr as *mut c_void);

            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that the `accept` and `accept-language` attributes round-trip.
    ///
    /// # Safety
    ///
    /// - `include` is owned by `doc`; the attribute values from
    ///   `bytes_to_xmlstr` are freed right after `tree::set_prop` copies them,
    ///   and the values returned by `tree::get_prop` are freed with
    ///   `xmlFreeImpl` after use; `doc` is freed with `tree::free_doc`.
    fn test_xinclude_accept_attributes() {
        unsafe {
            let (doc, root) = create_doc_with_xinclude_ns();
            let include = create_include_child(root, Some(b"data.xml"), None);

            let accept_val = crate::libxml2::xml::string::bytes_to_xmlstr(b"application/xml");
            tree::set_prop(include, ATTR_ACCEPT.as_ptr() as *const xmlChar, accept_val);
            allocator::xmlFreeImpl(accept_val as *mut c_void);

            let lang_val = crate::libxml2::xml::string::bytes_to_xmlstr(b"en");
            tree::set_prop(
                include,
                ATTR_ACCEPT_LANGUAGE.as_ptr() as *const xmlChar,
                lang_val,
            );
            allocator::xmlFreeImpl(lang_val as *mut c_void);

            let accept = tree::get_prop(include, ATTR_ACCEPT.as_ptr() as *const xmlChar);
            assert!(!accept.is_null());
            assert_eq!(xmlstr_to_bytes(accept), b"application/xml");
            allocator::xmlFreeImpl(accept as *mut c_void);

            let lang = tree::get_prop(include, ATTR_ACCEPT_LANGUAGE.as_ptr() as *const xmlChar);
            assert!(!lang.is_null());
            assert_eq!(xmlstr_to_bytes(lang), b"en");
            allocator::xmlFreeImpl(lang as *mut c_void);

            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that the `encoding` attribute round-trips through the tree.
    ///
    /// # Safety
    ///
    /// - `include` is owned by `doc`; `enc_val` is freed after `tree::set_prop`
    ///   copies it, `encoding` from `tree::get_prop` is freed after use, and
    ///   `doc` is freed with `tree::free_doc`.
    fn test_xinclude_encoding_attribute() {
        unsafe {
            let (doc, root) = create_doc_with_xinclude_ns();
            let include = create_include_child(root, Some(b"data.txt"), Some(b"text"));

            let enc_val = crate::libxml2::xml::string::bytes_to_xmlstr(b"UTF-8");
            tree::set_prop(include, ATTR_ENCODING.as_ptr() as *const xmlChar, enc_val);
            allocator::xmlFreeImpl(enc_val as *mut c_void);

            let encoding = tree::get_prop(include, ATTR_ENCODING.as_ptr() as *const xmlChar);
            assert!(!encoding.is_null());
            assert_eq!(xmlstr_to_bytes(encoding), b"UTF-8");
            allocator::xmlFreeImpl(encoding as *mut c_void);

            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that `xinclude_process` and `xinclude_process_flags` with zero
    /// flags behave identically.
    ///
    /// # Safety
    ///
    /// - `doc` is created by `create_simple_doc` and freed with `tree::free_doc`
    ///   after both calls, so the processor only dereferences live nodes.
    fn test_xinclude_process_flags_equivalence() {
        unsafe {
            let doc = create_simple_doc();
            let r1 = xinclude_process(doc);
            let r2 = xinclude_process_flags(doc, 0, ptr::null_mut());
            assert_eq!(r1, r2);
            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests `xinclude_process_flags` with the `XML_PARSE_NOXINCNODE` flag.
    ///
    /// # Safety
    ///
    /// - `doc` is created by `create_simple_doc` and freed with `tree::free_doc`
    ///   after the call, so all pointer dereferences target live nodes.
    fn test_xinclude_process_flags_noxincnode() {
        unsafe {
            let doc = create_simple_doc();
            let result = xinclude_process_flags(doc, XML_PARSE_NOXINCNODE, ptr::null_mut());
            assert_eq!(result, 0);
            tree::free_doc(doc);
        }
    }

    #[test]
    #[ignore = "pre-existing tree module cleanup bug with modified trees"]
    /// Tests processing a document with nested includes and fallbacks.
    ///
    /// # Safety
    ///
    /// - All nodes are created by the `tree` helpers, asserted non-NULL, and
    ///   owned by `doc`; `xinclude_process` walks the tree only while `doc` is
    ///   alive. The test is ignored because the tree cleanup path does not
    ///   free modified trees, and it deliberately leaks `doc` (no `free_doc`),
    ///   but every unsafe access targets nodes that remain live for the whole
    ///   test.
    fn test_complex_nested_includes_structure() {
        unsafe {
            // Build a doc with a complex structure including xi:include elements.
            let doc = tree::new_doc(ptr::null());
            assert!(!doc.is_null());
            let root = tree::new_child(
                doc as *mut _xmlNode,
                ptr::null_mut(),
                c"root".as_ptr() as *const xmlChar,
            );
            assert!(!root.is_null());
            create_ns(
                root,
                c"xi".as_ptr() as *const xmlChar,
                XINCLUDE_NS.as_ptr() as *const xmlChar,
            );

            create_include_child(root, Some(b"nonexistent1.xml"), None);

            let inc2 = create_include_child(root, Some(b"nonexistent2.xml"), None);
            let fb2 = create_fallback_child(inc2);
            tree::new_child(
                fb2,
                ptr::null_mut(),
                c"fallback-content".as_ptr() as *const xmlChar,
            );

            create_include_child(root, Some(b"nonexistent3.txt"), Some(b"text"));

            let result = xinclude_process(doc);
            assert!(result >= 0, "Complex structure: {}", result);
        }
    }

    #[test]
    /// Tests that `xinclude_process` leaves the document in a freeable state.
    ///
    /// # Safety
    ///
    /// - `doc` is created by `create_simple_doc`, processed while alive, and
    ///   freed with `tree::free_doc` at the end, so all dereferences target
    ///   live nodes.
    fn test_xinclude_process_xml_memory_cleanup() {
        unsafe {
            let doc = create_simple_doc();
            assert!(xinclude_process(doc) >= 0);
            tree::free_doc(doc);
        }
    }

    #[test]
    /// Tests that the walk skips XInclude start/end sentinel nodes.
    ///
    /// # Safety
    ///
    /// - `doc` and `root` are created by the helpers and stay alive until the
    ///   end of the test; the sentinel node is allocated by `tree::new_node`,
    ///   manually linked into `root`'s sibling list, and unlinked again before
    ///   `tree::free_node`; every dereference during linking, the
    ///   processing walk, and unlinking touches nodes that are still
    ///   allocated.
    fn test_xinclude_xinclude_start_end_nodes() {
        unsafe {
            let doc = create_simple_doc();
            let root = find_root_element(doc);
            assert!(!root.is_null());

            // Create a sentinel XML_XINCLUDE_START node attached to root.
            let sentinel =
                tree::new_node(ptr::null_mut(), c"XIncludeStart".as_ptr() as *const xmlChar);
            assert!(!sentinel.is_null());
            (*sentinel).type_ = XML_XINCLUDE_START as c_int;
            (*sentinel).doc = doc;
            // Link as next sibling of root's children (simple linking).
            let first_child = (*root).children;
            if !first_child.is_null() {
                // Insert sentinel after first child
                (*sentinel).parent = root;
                (*sentinel).prev = first_child;
                (*sentinel).next = (*first_child).next;
                if !(*first_child).next.is_null() {
                    (*(*first_child).next).prev = sentinel;
                }
                (*first_child).next = sentinel;
                if (*root).last == first_child {
                    (*root).last = sentinel;
                }
            }

            let count = xinclude_process_tree(root, 0, ptr::null_mut(), XIncludeBase::DocUrl);
            assert_eq!(count, 0, "Should not process sentinel nodes");

            // Unlink sentinel before freeing
            if !(*sentinel).prev.is_null() {
                (*(*sentinel).prev).next = (*sentinel).next;
            }
            if !(*sentinel).next.is_null() {
                (*(*sentinel).next).prev = (*sentinel).prev;
            }
            (*sentinel).prev = ptr::null_mut();
            (*sentinel).next = ptr::null_mut();
            (*sentinel).parent = ptr::null_mut();

            tree::free_node(sentinel);
            tree::free_doc(doc);
        }
    }

    /// The result of processing `<r xmlns:xi="{ns}">{body}</r>` (its URL
    /// `{dir}/main.xml`), what the document element then holds, and the last
    /// error's message.
    unsafe fn run_case(dir: &std::path::Path, ns: &str, body: &str) -> (c_int, String, String) {
        let xml = format!("<r xmlns:xi=\"{ns}\">{body}</r>");
        let url = format!("{}/main.xml\0", dir.display());
        unsafe {
            crate::libxml2::xml::globals::reset_last_error();
            let doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
                xml.as_ptr().cast(),
                c_int::try_from(xml.len()).unwrap(),
                url.as_ptr().cast(),
                ptr::null(),
                0,
            );
            assert!(!doc.is_null());
            let ret = xinclude_process_flags(doc, XML_PARSE_NOXINCNODE, ptr::null_mut());
            let mut out = String::new();
            let mut child = (*find_root_element(doc)).children;
            while !child.is_null() {
                let name = String::from_utf8_lossy(xmlstr_to_bytes((*child).name)).into_owned();
                if (*child).type_ == XML_TEXT_NODE as c_int {
                    out.push_str(&String::from_utf8_lossy(xmlstr_to_bytes((*child).content)));
                } else {
                    out.push_str(&format!("<{name}>"));
                }
                child = (*child).next;
            }
            let err = crate::libxml2::xml::globals::get_last_error();
            let msg = if err.is_null() || (*err).message.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr((*err).message)
                    .to_string_lossy()
                    .replace(&dir.display().to_string(), "DIR")
            };
            tree::free_doc(doc);
            (ret, out, msg)
        }
    }

    #[test]
    /// libxml2 2.9.14's XInclude rules, with the results php8.5 gives: a
    /// fragment in `href` is the XPointer only under the 2001 namespace, a
    /// shorthand XPointer names an ID (not a plain `id` attribute), a failed
    /// include without a fallback is an error and makes the result -1, and
    /// a text include reads its resource as is.
    fn test_xinclude_matches_libxml2_2_9_14() {
        let dir = std::env::temp_dir().join(format!("xinclude-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("inc.xml"),
            "<doc><p id=\"a\">A</p><p xml:id=\"x\">X</p></doc>",
        )
        .unwrap();
        std::fs::write(dir.join("t.txt"), "hello & <text>").unwrap();
        std::fs::write(
            dir.join("bad.txt"),
            "bad\u{1}char in the middle of the text",
        )
        .unwrap();
        let old = "http://www.w3.org/2001/XInclude";
        let new = "http://www.w3.org/2003/XInclude";
        let cases: &[(&str, &str, c_int, &str, &str)] = &[
            (old, r#"<xi:include href="inc.xml"/>"#, 1, "<doc>", ""),
            (
                old,
                r#"<xi:include href="inc.xml#xpointer(/doc)"/>"#,
                1,
                "<doc>",
                "",
            ),
            (
                old,
                r#"<xi:include href="inc.xml#a"/>"#,
                -1,
                "<include>",
                "could not load DIR/inc.xml#a, and no fallback was found\n",
            ),
            (old, r#"<xi:include href="inc.xml#x"/>"#, 1, "<p>", ""),
            (
                new,
                r#"<xi:include href="inc.xml#a"/>"#,
                -1,
                "<include>",
                "Invalid fragment identifier in URI DIR/inc.xml#a use the xpointer attribute\n",
            ),
            (
                old,
                r##"<xi:include href="#a"/>"##,
                -1,
                "<include>",
                "could not load DIR/main.xml#a, and no fallback was found\n",
            ),
            (
                old,
                r#"<xi:include href="t.txt" parse="text"/>"#,
                1,
                "hello & <text>",
                "",
            ),
            (
                old,
                r#"<xi:include href="t.txt#a" parse="text"/>"#,
                -1,
                "<include>",
                "could not load DIR/t.txt#a, and no fallback was found\n",
            ),
            (
                old,
                r#"<xi:include href="bad.txt" parse="text"/>"#,
                -1,
                "<include>",
                "could not load DIR/bad.txt, and no fallback was found\n",
            ),
            (
                old,
                r#"<xi:include href="t.txt" parse="html"/>"#,
                -1,
                "<include>",
                "invalid value html for 'parse'\n",
            ),
            (
                old,
                r#"<xi:include href="main.xml"/>"#,
                -1,
                "<include>",
                "detected a local recursion with no xpointer in DIR/main.xml\n",
            ),
            (
                old,
                r#"<xi:include href="nope.xml"><xi:fallback><f/></xi:fallback></xi:include>"#,
                1,
                "<f>",
                "",
            ),
            (
                old,
                r#"<xi:include href="nope.xml"><xi:fallback/><xi:fallback/></xi:include>"#,
                -1,
                "<include>",
                "include has multiple fallback children\n",
            ),
            (
                old,
                r#"<a/><xi:include xpointer="xpointer(/r/a)"/>"#,
                1,
                "<a><a>",
                "",
            ),
        ];
        for &(ns, body, ret, out, msg) in cases {
            let (got_ret, got_out, got_msg) = unsafe { run_case(&dir, ns, body) };
            assert_eq!(got_ret, ret, "{body}");
            assert_eq!(got_out, out, "{body}");
            if !msg.is_empty() {
                assert_eq!(got_msg, msg, "{body}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
