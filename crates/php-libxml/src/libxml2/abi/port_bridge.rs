// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! C-ABI exports that run on the crate's own ports of libxml2 2.9.14
//! (`crate::port`) instead of the 2.15 code libxml-rs ships, so they behave
//! as the libxml2 C PHP links here does. Each port was checked against
//! libxml2 2.9.14 by its oracle test while that library was linked.
//!
//! The exports in `exports_*.rs` call these; the pointers are the same C
//! structs `crate::ffi` declares, so they are passed through by cast.

use core::ffi::{c_char, c_int};
use core::ptr;

use crate::libxml2::abi::structs::{_xmlAttr, _xmlDoc, _xmlNode, _xmlNs};
use crate::libxml2::abi::types::xmlChar;
use crate::port;
use crate::raw::tree as rt;

/// `XML_HTML_DOCUMENT_NODE`.
const HTML_DOCUMENT_NODE: c_int = 13;

/// The bytes of a C string, `None` for NULL.
///
/// # Safety
/// `p` must be NULL or a NUL-terminated string live for `'a`.
unsafe fn opt<'a>(p: *const xmlChar) -> Option<&'a [u8]> {
    // SAFETY: per the contract.
    unsafe { crate::raw::opt_slice(p) }
}

/// A fresh `xmlMalloc` copy of `v`, NUL-terminated.
fn to_xml(v: &[u8]) -> *mut xmlChar {
    // SAFETY: a plain allocation of v.len() + 1 bytes.
    let p = unsafe { crate::libxml2::abi::allocator::xmlMallocImpl(v.len() + 1) }.cast::<xmlChar>();
    if !p.is_null() {
        // SAFETY: p has room for v and the terminator.
        unsafe {
            ptr::copy_nonoverlapping(v.as_ptr(), p, v.len());
            *p.add(v.len()) = 0;
        }
    }
    p
}

/// [`to_xml`] of `Some`, NULL for `None`.
fn opt_to_xml(v: Option<Vec<u8>>) -> *mut xmlChar {
    v.map_or(ptr::null_mut(), |v| to_xml(&v))
}

/// `xmlParseCharEncoding(name)`.
///
/// # Safety
/// `name` must be NULL or a C string.
pub(crate) unsafe fn parse_char_encoding(name: *const c_char) -> c_int {
    // SAFETY: per the contract.
    match unsafe { opt(name.cast()) } {
        None => 0,
        Some(n) => port::encoding::parse_char_encoding(n, crate::raw::c_toupper),
    }
}

/// `xmlUTF8Strlen(utf)`.
///
/// # Safety
/// `utf` must be NULL or a C string.
pub(crate) unsafe fn utf8_strlen(utf: *const xmlChar) -> c_int {
    // SAFETY: per the contract.
    unsafe { opt(utf) }.map_or(-1, port::xmlstring::utf8_strlen)
}

/// `xmlUTF8Strsize(utf, len)`.
///
/// # Safety
/// `utf` must be NULL or a C string.
pub(crate) unsafe fn utf8_strsize(utf: *const xmlChar, len: c_int) -> c_int {
    // SAFETY: per the contract.
    unsafe { opt(utf) }.map_or(0, |s| port::xmlstring::utf8_strsize(s, len))
}

/// `xmlUTF8Strndup(utf, len)`.
///
/// # Safety
/// `utf` must be NULL or a C string.
pub(crate) unsafe fn utf8_strndup(utf: *const xmlChar, len: c_int) -> *mut xmlChar {
    // SAFETY: per the contract.
    opt_to_xml(unsafe { opt(utf) }.and_then(|s| port::xmlstring::utf8_strndup(s, len)))
}

/// `xmlUTF8Strpos(utf, pos)`: a pointer into `utf`.
///
/// # Safety
/// `utf` must be NULL or a C string.
pub(crate) unsafe fn utf8_strpos(utf: *const xmlChar, pos: c_int) -> *const xmlChar {
    // SAFETY: per the contract.
    match unsafe { opt(utf) }.and_then(|s| port::xmlstring::utf8_strpos(s, pos)) {
        // SAFETY: the offset is at most the string's length.
        Some(off) => unsafe { utf.add(off) },
        None => ptr::null(),
    }
}

/// `xmlUTF8Strsub(utf, start, len)`.
///
/// # Safety
/// `utf` must be NULL or a C string.
pub(crate) unsafe fn utf8_strsub(utf: *const xmlChar, start: c_int, len: c_int) -> *mut xmlChar {
    // SAFETY: per the contract.
    opt_to_xml(unsafe { opt(utf) }.and_then(|s| port::xmlstring::utf8_strsub(s, start, len)))
}

/// `xmlGetUTF8Char(utf, &len)`.
///
/// # Safety
/// `utf` must be NULL or hold `*len` readable bytes; `len` NULL or
/// writable.
pub(crate) unsafe fn get_utf8_char(utf: *const u8, len: *mut c_int) -> c_int {
    if len.is_null() {
        return -1;
    }
    // SAFETY: per the contract.
    let avail = usize::try_from(unsafe { *len }).unwrap_or(0).min(4);
    let decoded = if utf.is_null() {
        None
    } else {
        // SAFETY: the caller vouches for *len bytes, of which at most 4 are read.
        port::xmlstring::get_utf8_char(unsafe { core::slice::from_raw_parts(utf, avail) })
    };
    let (code, size) = decoded.map_or((-1, 0), |(c, n)| {
        (
            c_int::try_from(c).unwrap_or(-1),
            c_int::try_from(n).unwrap_or(0),
        )
    });
    // SAFETY: per the contract.
    unsafe { *len = size };
    code
}

/// `xmlSplitQName2(name, &prefix)`.
///
/// # Safety
/// `name` must be NULL or a C string, `prefix` NULL or writable.
pub(crate) unsafe fn split_qname2(name: *const xmlChar, prefix: *mut *mut xmlChar) -> *mut xmlChar {
    if prefix.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: per the contract.
    unsafe { *prefix = ptr::null_mut() };
    // SAFETY: per the contract.
    let Some(n) = (unsafe { opt(name) }) else {
        return ptr::null_mut();
    };
    match port::tree::split_qname2(n) {
        None => ptr::null_mut(),
        Some((p, local)) => {
            // SAFETY: prefix is writable.
            unsafe { *prefix = to_xml(p) };
            to_xml(local)
        }
    }
}

/// `xmlValidateName`, `xmlValidateNCName` and `xmlValidateQName`: 0 when
/// valid, 1 when not, -1 for NULL.
///
/// # Safety
/// `value` must be NULL or a C string.
pub(crate) unsafe fn validate(
    value: *const xmlChar,
    space: c_int,
    check: fn(&[u8], bool) -> bool,
) -> c_int {
    // SAFETY: per the contract.
    match unsafe { opt(value) } {
        None => -1,
        Some(v) => c_int::from(!check(v, space != 0)),
    }
}

/// `xmlGetNodePath(node)`.
///
/// # Safety
/// `node` must be NULL or a live node.
pub(crate) unsafe fn node_path(node: *const _xmlNode) -> *mut xmlChar {
    // SAFETY: per the contract.
    opt_to_xml(unsafe { rt::node_path(node.cast()) })
}

/// `xmlNodeGetBase(doc, cur)`.
///
/// # Safety
/// `doc` and `cur` must be NULL or live.
pub(crate) unsafe fn node_get_base(doc: *const _xmlDoc, cur: *const _xmlNode) -> *mut xmlChar {
    // SAFETY: per the contract.
    opt_to_xml(unsafe { rt::node_get_base(doc.cast(), cur.cast()) })
}

/// `xmlNodeGetContent(cur)`.
///
/// # Safety
/// `cur` must be NULL or a live node.
pub(crate) unsafe fn node_get_content(cur: *const _xmlNode) -> *mut xmlChar {
    if cur.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: per the contract.
    opt_to_xml(unsafe { rt::node_get_content(cur.cast()) })
}

/// `xmlNodeListGetString(doc, list, 1)`.
///
/// # Safety
/// `list` must be NULL or a live node.
pub(crate) unsafe fn node_list_get_string_inline(list: *const _xmlNode) -> *mut xmlChar {
    // SAFETY: per the contract.
    opt_to_xml(unsafe { rt::node_list_get_string(list.cast()) })
}

/// What a namespace search found, the `xml` prefix being left to the
/// caller, which may have to create its declaration.
pub(crate) enum NsSearch {
    /// The declaration, or NULL.
    Done(*mut _xmlNs),
    /// The `xml` namespace.
    Xml,
}

/// `xmlSearchNs(doc, node, prefix)` but for the `xml` prefix.
///
/// # Safety
/// `node` must be NULL or a live node, `prefix` NULL or a C string.
pub(crate) unsafe fn search_ns(node: *mut _xmlNode, prefix: *const xmlChar) -> NsSearch {
    // SAFETY: per the contract.
    match unsafe { rt::search_ns_lookup(node.cast(), prefix) } {
        Some(port::tree::NsLookup::Found(ns)) => NsSearch::Done(ns.cast()),
        Some(port::tree::NsLookup::Xml) => NsSearch::Xml,
        Some(port::tree::NsLookup::Missing) | None => NsSearch::Done(ptr::null_mut()),
    }
}

/// `xmlSearchNsByHref(doc, node, href)` but for the XML namespace.
///
/// # Safety
/// `node` must be NULL or a live node, `href` NULL or a C string.
pub(crate) unsafe fn search_ns_by_href(node: *mut _xmlNode, href: *const xmlChar) -> NsSearch {
    // SAFETY: per the contract.
    match unsafe { rt::search_ns_by_href_lookup(node.cast(), href) } {
        Some(port::tree::NsLookup::Found(ns)) => NsSearch::Done(ns.cast()),
        Some(port::tree::NsLookup::Xml) => NsSearch::Xml,
        Some(port::tree::NsLookup::Missing) | None => NsSearch::Done(ptr::null_mut()),
    }
}

/// `xmlGetProp(node, name)`.
///
/// # Safety
/// `node` must be NULL or a live node, `name` NULL or a C string.
pub(crate) unsafe fn get_prop(node: *const _xmlNode, name: *const xmlChar) -> *mut xmlChar {
    // SAFETY: per the contract.
    let Some(n) = (unsafe { opt(name) }) else {
        return ptr::null_mut();
    };
    // SAFETY: per the contract.
    opt_to_xml(unsafe { rt::get_prop(node.cast(), n) })
}

/// `xmlGetNsProp(node, name, ns)`.
///
/// # Safety
/// `node` must be NULL or a live node, `name` and `ns` NULL or C strings.
pub(crate) unsafe fn get_ns_prop(
    node: *const _xmlNode,
    name: *const xmlChar,
    ns: *const xmlChar,
) -> *mut xmlChar {
    // SAFETY: per the contract.
    let Some(n) = (unsafe { opt(name) }) else {
        return ptr::null_mut();
    };
    // SAFETY: per the contract.
    opt_to_xml(unsafe { rt::get_ns_prop(node.cast(), n, opt(ns)) })
}

/// `xmlGetNoNsProp(node, name)`.
///
/// # Safety
/// `node` must be NULL or a live node, `name` NULL or a C string.
pub(crate) unsafe fn get_no_ns_prop(node: *const _xmlNode, name: *const xmlChar) -> *mut xmlChar {
    // SAFETY: per the contract.
    let Some(n) = (unsafe { opt(name) }) else {
        return ptr::null_mut();
    };
    // SAFETY: per the contract.
    opt_to_xml(unsafe { rt::get_no_ns_prop(node.cast(), n) })
}

/// `xmlHasProp(node, name)`.
///
/// # Safety
/// `node` must be NULL or a live node, `name` NULL or a C string.
pub(crate) unsafe fn has_prop(node: *const _xmlNode, name: *const xmlChar) -> *mut _xmlAttr {
    // SAFETY: per the contract.
    let Some(n) = (unsafe { opt(name) }) else {
        return ptr::null_mut();
    };
    // SAFETY: per the contract.
    unsafe { rt::has_prop(node.cast(), n) }.cast()
}

/// `xmlHasNsProp(node, name, ns)`.
///
/// # Safety
/// `node` must be NULL or a live node, `name` and `ns` NULL or C strings.
pub(crate) unsafe fn has_ns_prop(
    node: *const _xmlNode,
    name: *const xmlChar,
    ns: *const xmlChar,
) -> *mut _xmlAttr {
    // SAFETY: per the contract.
    let Some(n) = (unsafe { opt(name) }) else {
        return ptr::null_mut();
    };
    // SAFETY: per the contract.
    unsafe { rt::has_ns_prop(node.cast(), n, opt(ns)) }.cast()
}

/// `xmlEncodeEntitiesReentrant(doc, input)`: input that is not UTF-8
/// gives a document without an encoding the encoding `ISO-8859-1`.
///
/// # Safety
/// `doc` must be NULL or a live document, `input` NULL or a C string.
pub(crate) unsafe fn encode_entities_reentrant(
    doc: *mut _xmlDoc,
    input: *const xmlChar,
) -> *mut xmlChar {
    // SAFETY: per the contract.
    let Some(text) = (unsafe { opt(input) }) else {
        return ptr::null_mut();
    };
    // SAFETY: doc is NULL or live.
    let mut state = unsafe {
        doc.as_ref().map(|d| port::entities::DocState {
            html: d.type_ == HTML_DOCUMENT_NODE,
            has_encoding: !d.encoding.is_null(),
        })
    };
    let had_encoding = state.is_some_and(|s| s.has_encoding);
    let out = port::entities::encode_entities_reentrant(state.as_mut(), text);
    if state.is_some_and(|s| s.has_encoding) && !had_encoding {
        // SAFETY: doc is live and had no encoding string; it owns the copy.
        unsafe { (*doc).encoding = to_xml(b"ISO-8859-1").cast() };
    }
    to_xml(&out)
}

/// `htmlGetMetaEncoding(doc)`: a pointer into the `content` attribute.
///
/// # Safety
/// `doc` must be NULL or a live document.
pub(crate) unsafe fn meta_encoding(doc: *const _xmlDoc) -> *const xmlChar {
    if doc.is_null() {
        return ptr::null();
    }
    // SAFETY: per the contract.
    unsafe { rt::meta_encoding_ptr(doc.cast()) }
}

/// `xmlBuildURI(uri, base)`.
///
/// # Safety
/// `uri` and `base` must be NULL or C strings.
pub(crate) unsafe fn build_uri(uri: *const xmlChar, base: *const xmlChar) -> *mut xmlChar {
    // SAFETY: per the contract.
    let Some(u) = (unsafe { opt(uri) }) else {
        return ptr::null_mut();
    };
    // SAFETY: per the contract.
    opt_to_xml(port::uri::build_uri(u, unsafe { opt(base) }))
}

/// `xmlURIEscapeStr(str, list)`.
///
/// # Safety
/// `s` and `list` must be NULL or C strings.
pub(crate) unsafe fn uri_escape_str(s: *const xmlChar, list: *const xmlChar) -> *mut xmlChar {
    // SAFETY: per the contract.
    let Some(text) = (unsafe { opt(s) }) else {
        return ptr::null_mut();
    };
    // SAFETY: per the contract.
    opt_to_xml(port::uri::uri_escape_str(
        text,
        unsafe { opt(list) }.unwrap_or_default(),
    ))
}

/// `xmlNormalizeURIPath(path)`, in place.
///
/// # Safety
/// `path` must be NULL or a writable C string.
pub(crate) unsafe fn normalize_uri_path(path: *mut c_char) -> c_int {
    // SAFETY: per the contract.
    let Some(p) = (unsafe { opt(path.cast()) }) else {
        return -1;
    };
    let mut v = p.to_vec();
    port::uri::normalize_uri_path(&mut v);
    let n = v.len().min(p.len());
    // SAFETY: normalising never lengthens the path, so it fits in place.
    unsafe {
        ptr::copy_nonoverlapping(v.as_ptr(), path.cast::<u8>(), n);
        *path.cast::<u8>().add(n) = 0;
    }
    0
}

/// `xmlCanonicPath(path)`.
///
/// # Safety
/// `path` must be NULL or a C string.
pub(crate) unsafe fn canonic_path(path: *const xmlChar) -> *mut xmlChar {
    // SAFETY: per the contract.
    opt_to_xml(unsafe { opt(path) }.map(port::uri::canonic_path))
}

/// `xmlPathToURI(path)`.
///
/// # Safety
/// `path` must be NULL or a C string.
pub(crate) unsafe fn path_to_uri(path: *const xmlChar) -> *mut xmlChar {
    // SAFETY: per the contract.
    opt_to_xml(unsafe { opt(path) }.and_then(port::uri::path_to_uri))
}
