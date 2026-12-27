// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2 2.9.14's name validators, `QName` splitters and
//! tree readers, for checking [`crate::port::tree`] against them.
//!
//! Each document is parsed twice, by 2.9.14 and by our libxml2 (the
//! ports read our trees: 2.9.14's hash tables and dictionary are not
//! ours), and the two trees are walked in step, which also checks that
//! the parsers built the same tree. 2.9.14's `xmlDoc`, `xmlNode`,
//! `xmlAttr`, `xmlNs` and declarations have our layout (the fields 2.15
//! adds come last). A node or namespace an answer points to is compared
//! by its place in its own tree.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, CStr};
use std::ptr;

use super::{c_string, opt_bytes};
use crate::ffi;

/// 2.9.14's functions, under their C names and with their C signatures.
#[allow(non_snake_case)]
mod sys {
    use std::ffi::{c_char, c_int, c_long};

    use crate::ffi::{xmlAttr, xmlChar, xmlDoc, xmlDtd, xmlNode, xmlNs};
    use crate::raw::oracle_lib::{c, c_call};

    macro_rules! wrap {
        ($($name:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => {$(
            /// The C function of this name.
            ///
            /// # Safety
            /// As for the C function.
            pub(super) unsafe fn $name($($a: $t),*) -> $r {
                // SAFETY: as the caller guarantees.
                unsafe { c_call!(c(), $name($($a => $t),*) -> $r) }
            }
        )*};
    }

    wrap! {
        xmlValidateName(value: *const xmlChar, space: c_int) -> c_int;
        xmlValidateNCName(value: *const xmlChar, space: c_int) -> c_int;
        xmlValidateQName(value: *const xmlChar, space: c_int) -> c_int;
        xmlSplitQName2(name: *const xmlChar, prefix: *mut *mut xmlChar) -> *mut xmlChar;
        xmlSplitQName3(name: *const xmlChar, len: *mut c_int) -> *const xmlChar;
        xmlReadMemory(buffer: *const c_char, size: c_int, url: *const c_char, encoding: *const c_char, options: c_int) -> *mut xmlDoc;
        xmlGetNodePath(node: *const xmlNode) -> *mut xmlChar;
        xmlGetNsList(doc: *const xmlDoc, node: *const xmlNode) -> *mut *mut xmlNs;
        xmlSearchNs(doc: *mut xmlDoc, node: *mut xmlNode, prefix: *const xmlChar) -> *mut xmlNs;
        xmlSearchNsByHref(doc: *mut xmlDoc, node: *mut xmlNode, href: *const xmlChar) -> *mut xmlNs;
        xmlDocGetRootElement(doc: *const xmlDoc) -> *mut xmlNode;
        xmlGetIntSubset(doc: *const xmlDoc) -> *mut xmlDtd;
        xmlIsBlankNode(node: *const xmlNode) -> c_int;
        xmlGetLineNo(node: *const xmlNode) -> c_long;
        xmlNodeGetContent(node: *const xmlNode) -> *mut xmlChar;
        xmlNodeListGetString(doc: *mut xmlDoc, list: *const xmlNode, in_line: c_int) -> *mut xmlChar;
        xmlHasProp(node: *const xmlNode, name: *const xmlChar) -> *mut xmlAttr;
        xmlGetProp(node: *const xmlNode, name: *const xmlChar) -> *mut xmlChar;
        xmlGetNoNsProp(node: *const xmlNode, name: *const xmlChar) -> *mut xmlChar;
        xmlHasNsProp(node: *const xmlNode, name: *const xmlChar, ns: *const xmlChar) -> *mut xmlAttr;
        xmlGetNsProp(node: *const xmlNode, name: *const xmlChar, ns: *const xmlChar) -> *mut xmlChar;
        xmlNodeGetBase(doc: *const xmlDoc, node: *const xmlNode) -> *mut xmlChar;
    }

    /// `xmlFreeDoc`.
    ///
    /// # Safety
    /// `doc` must be a document 2.9.14 made.
    pub(super) unsafe fn xmlFreeDoc(doc: *mut xmlDoc) {
        // SAFETY: as the caller guarantees.
        unsafe { c_call!(c(), xmlFreeDoc(doc => *mut xmlDoc)) }
    }

    /// Frees what 2.9.14 allocated.
    ///
    /// # Safety
    /// `p` must be NULL or 2.9.14's allocation.
    pub(super) unsafe fn free(p: *mut std::ffi::c_void) {
        // SAFETY: as the caller guarantees.
        unsafe { c().free(p) }
    }

    /// The bytes of 2.9.14's string `p`, which is freed.
    ///
    /// # Safety
    /// `p` must be NULL or 2.9.14's string.
    pub(super) unsafe fn take(p: *mut xmlChar) -> Option<Vec<u8>> {
        // SAFETY: as the caller guarantees.
        unsafe { c().take(p) }
    }
}

macro_rules! validator {
    ($name:ident, $c:ident) => {
        pub(crate) fn $name(s: &[u8], space: bool) -> bool {
            let c = c_string(s);
            // SAFETY: valid C string.
            crate::raw::oracle_lib::errors_of(|| unsafe {
                sys::$c(c.as_ptr().cast(), c_int::from(space)) == 0
            })
        }
    };
}

validator!(validate_name, xmlValidateName);
validator!(validate_ncname, xmlValidateNCName);
validator!(validate_qname, xmlValidateQName);

/// `(prefix, local)`.
pub(crate) fn split_qname2(s: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let c = c_string(s);
    let mut prefix: *mut u8 = ptr::null_mut();
    // SAFETY: valid C string; both results are ours to free.
    unsafe {
        let local = sys::take(sys::xmlSplitQName2(c.as_ptr().cast(), &raw mut prefix));
        let prefix = sys::take(prefix);
        local.map(|l| (prefix.unwrap_or_default(), l))
    }
}

/// `(prefix length, local)`.
pub(crate) fn split_qname3(s: &[u8]) -> Option<(usize, Vec<u8>)> {
    let c = c_string(s);
    let mut len: c_int = -1;
    // SAFETY: valid C string; the result points into it.
    unsafe {
        let local = opt_bytes(sys::xmlSplitQName3(c.as_ptr().cast(), &raw mut len).cast())?;
        Some((usize::try_from(len).ok()?, local))
    }
}

/// One stop of a walk: a node (a document, attribute or declaration
/// included) or a namespace declaration.
#[derive(Clone, Copy)]
enum Item {
    Node(*mut ffi::xmlNode),
    Ns(*mut ffi::xmlNs),
}

/// The walk the comparisons make: from the document, each node, its
/// attributes, and (with `ns_decls`) its namespace declarations, not
/// below entity references (whose children are their declaration, which
/// can lead back to them) nor, unless `enter_dtd`, below the DTD.
///
/// # Safety
/// `doc` must be a live document.
unsafe fn walk(doc: *mut ffi::xmlDoc, ns_decls: bool, enter_dtd: bool) -> Vec<Item> {
    let mut out = Vec::new();
    let mut stack = vec![doc.cast::<ffi::xmlNode>()];
    // SAFETY: every pointer followed is a live node of `doc`.
    unsafe {
        while let Some(n) = stack.pop() {
            out.push(Item::Node(n));
            let t = (*n).type_;
            if t == ffi::XML_ELEMENT_NODE {
                let mut a = (*n).properties;
                while !a.is_null() {
                    stack.push(a.cast());
                    a = (*a).next;
                }
                if ns_decls {
                    let mut ns = (*n).nsDef;
                    while !ns.is_null() {
                        out.push(Item::Ns(ns));
                        ns = (*ns).next;
                    }
                }
            }
            if t != ffi::XML_ENTITY_REF_NODE && (enter_dtd || t != ffi::XML_DTD_NODE) {
                let mut c = (*n).children;
                while !c.is_null() {
                    stack.push(c);
                    c = (*c).next;
                }
            }
        }
    }
    out
}

/// A document of each library, read from the same bytes.
struct Pair {
    c: *mut ffi::xmlDoc,
    ours: *mut ffi::xmlDoc,
    /// The place of every node and namespace declaration of each tree, the
    /// DTD included.
    places: [HashMap<usize, usize>; 2],
}

impl Pair {
    fn new(xml: &[u8], url: Option<&CStr>, options: c_int) -> Self {
        super::ensure_init();
        // The trees are compared, not the messages: both libraries would
        // print their warnings (an element of entity text whose namespace
        // is bound outside it) and errors straight to stderr.
        let options = options | ffi::XML_PARSE_NOERROR | ffi::XML_PARSE_NOWARNING;
        let len = c_int::try_from(xml.len()).unwrap_or(c_int::MAX);
        let u = url.map_or(ptr::null(), CStr::as_ptr);
        let buf = xml.as_ptr().cast::<c_char>();
        // SAFETY: both parsers read `len` bytes of `xml`.
        let (c, ours) = unsafe {
            (
                sys::xmlReadMemory(buf, len, u, ptr::null(), options),
                ffi::xmlReadMemory(buf, len, u, ptr::null(), options),
            )
        };
        assert!(!c.is_null(), "2.9.14 cannot parse the test document");
        assert!(!ours.is_null(), "we cannot parse what 2.9.14 parses");
        let mut pair = Pair {
            c,
            ours,
            places: [HashMap::new(), HashMap::new()],
        };
        for (side, doc) in [c, ours].into_iter().enumerate() {
            // SAFETY: a live document.
            for (i, item) in unsafe { walk(doc, true, true) }.into_iter().enumerate() {
                let addr = match item {
                    Item::Node(n) => n as usize,
                    Item::Ns(ns) => ns as usize,
                };
                pair.places[side].insert(addr, i);
            }
        }
        pair
    }

    /// Both walks, in step.
    ///
    /// # Panics
    /// When the two trees differ in shape or node types.
    fn walks(&self, ns_decls: bool, enter_dtd: bool) -> Vec<(Item, Item)> {
        // SAFETY: live documents.
        let (c, ours) = unsafe {
            (
                walk(self.c, ns_decls, enter_dtd),
                walk(self.ours, ns_decls, enter_dtd),
            )
        };
        let same = c.len() == ours.len()
            && c.iter().zip(&ours).all(|(a, b)| match (a, b) {
                // SAFETY: live nodes.
                (Item::Node(x), Item::Node(y)) => unsafe { (**x).type_ == (**y).type_ },
                (Item::Ns(_), Item::Ns(_)) => true,
                _ => false,
            });
        assert!(
            same,
            "the parsers built different trees:\n2.9.14:\n{}\nours:\n{}",
            dump(&c),
            dump(&ours)
        );
        c.into_iter().zip(ours).collect()
    }

    /// Where `addr` is in the tree of `side` (0 for 2.9.14): `NULL`, `#n`
    /// in the walk, `oldNs#n` among the document's own namespaces, or `?`.
    fn place(&self, side: usize, addr: usize) -> String {
        if addr == 0 {
            return "NULL".to_owned();
        }
        if let Some(i) = self.places[side].get(&addr) {
            return format!("#{i}");
        }
        let doc = if side == 0 { self.c } else { self.ours };
        // SAFETY: a live document; its oldNs list is NULL-terminated.
        unsafe {
            let mut ns = (*doc).oldNs;
            let mut i = 0;
            while !ns.is_null() {
                if ns as usize == addr {
                    return format!("oldNs#{i}");
                }
                ns = (*ns).next;
                i += 1;
            }
        }
        "?".to_owned()
    }

    /// [`Pair::place`] as a number: the place in the walk, -1 for `NULL`,
    /// -2 otherwise.
    fn index(&self, side: usize, addr: usize) -> i64 {
        if addr == 0 {
            return -1;
        }
        self.places[side]
            .get(&addr)
            .map_or(-2, |&i| i64::try_from(i).unwrap_or(-2))
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        // SAFETY: each document is freed once, by its own library.
        unsafe {
            sys::xmlFreeDoc(self.c);
            ffi::xmlFreeDoc(self.ours);
        }
    }
}

/// A walk, one item a line: the type, name and content.
fn dump(items: &[Item]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for item in items {
        // SAFETY: live nodes and namespaces.
        unsafe {
            match *item {
                Item::Node(n) => {
                    let t = (*n).type_;
                    let name = opt_bytes((*n).name.cast()).unwrap_or_default();
                    // Only these node types keep a string at `content`'s
                    // offset: in element and attribute declarations it is a
                    // content model or two ints.
                    let content = if matches!(
                        t,
                        ffi::XML_TEXT_NODE
                            | ffi::XML_CDATA_SECTION_NODE
                            | ffi::XML_PI_NODE
                            | ffi::XML_COMMENT_NODE
                            | ffi::XML_ENTITY_DECL
                    ) {
                        opt_bytes((*n).content.cast()).unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    let _ = writeln!(
                        out,
                        "  {t} {:?} {:?}",
                        String::from_utf8_lossy(&name),
                        String::from_utf8_lossy(&content)
                    );
                }
                Item::Ns(ns) => {
                    let p = opt_bytes((*ns).prefix.cast()).unwrap_or_default();
                    let _ = writeln!(out, "  ns {:?}", String::from_utf8_lossy(&p));
                }
            }
        }
    }
    out
}

fn node(item: Item) -> *mut ffi::xmlNode {
    match item {
        Item::Node(n) => n,
        Item::Ns(ns) => ns.cast(),
    }
}

/// A path from libxml2 and one from the port.
pub(crate) type PathPair = (Option<Vec<u8>>, Option<Vec<u8>>);

/// `xmlGetNodePath` and the port's [`super::tree::node_path`] for every
/// node of the document `xml` parses to: the document, each node below
/// it outside the DTD and entity references, attributes and their
/// children, and namespace declarations.
pub(crate) fn node_paths(xml: &[u8]) -> Vec<PathPair> {
    let pair = Pair::new(xml, None, 0);
    pair.walks(true, false)
        .into_iter()
        // SAFETY: live nodes of the two documents.
        .map(|(c, o)| unsafe {
            (
                sys::take(sys::xmlGetNodePath(node(c))),
                super::tree::node_path(node(o)),
            )
        })
        .collect()
}

/// `xmlGetNsList` and the port's [`super::tree::ns_list`], as places, for
/// every node and attribute of the document `xml` parses to.
pub(crate) fn ns_lists(xml: &[u8]) -> Vec<(Vec<String>, Vec<String>)> {
    let pair = Pair::new(xml, None, 0);
    let mut out = Vec::new();
    for (c, o) in pair.walks(false, false) {
        let mut want = Vec::new();
        // SAFETY: live nodes; the C list is NULL-terminated and 2.9.14's to
        // free.
        unsafe {
            let list = sys::xmlGetNsList(pair.c, node(c));
            if !list.is_null() {
                let mut i = 0;
                while !(*list.add(i)).is_null() {
                    want.push(pair.place(0, *list.add(i) as usize));
                    i += 1;
                }
                sys::free(list.cast());
            }
        }
        // SAFETY: a live node of our document.
        let got = unsafe { super::tree::ns_list(node(o)) }
            .into_iter()
            .map(|ns| pair.place(1, ns as usize))
            .collect();
        out.push((want, got));
    }
    out
}

/// One lookup: what was asked, libxml2's answer and the port's.
pub(crate) type NsSearch = (String, String, String);

/// `xmlSearchNs` and `xmlSearchNsByHref` against the ports, for every node
/// and attribute of the document `xml` parses to and a set of prefixes
/// and namespaces, `xml` and the XML namespace included.
pub(crate) fn ns_searches(xml: &[u8]) -> Vec<NsSearch> {
    const PREFIXES: [Option<&CStr>; 8] = [
        None,
        Some(c"p"),
        Some(c"q"),
        Some(c"p2"),
        Some(c"n"),
        Some(c"x"),
        Some(c"xml"),
        Some(c""),
    ];
    const HREFS: [&CStr; 7] = [
        c"urn:p",
        c"urn:q",
        c"urn:p3",
        c"urn:d",
        c"urn:n",
        c"urn:none",
        c"http://www.w3.org/XML/1998/namespace",
    ];
    let pair = Pair::new(xml, None, 0);
    let mut out = Vec::new();
    for (c, o) in pair.walks(false, false) {
        let (c, o) = (node(c), node(o));
        // SAFETY: live nodes of the two documents.
        unsafe {
            for prefix in PREFIXES {
                let p = prefix.map_or(ptr::null(), |p| p.as_ptr().cast::<u8>());
                let want = sys::xmlSearchNs(pair.c, c, p) as usize;
                let got = super::tree::search_ns(pair.ours, o, p) as usize;
                out.push((
                    format!("xmlSearchNs({prefix:?}) at type {}", (*c).type_),
                    pair.place(0, want),
                    pair.place(1, got),
                ));
            }
            for href in HREFS {
                let h = href.as_ptr().cast::<u8>();
                let want = sys::xmlSearchNsByHref(pair.c, c, h) as usize;
                let got = super::tree::search_ns_by_href(pair.ours, o, h) as usize;
                out.push((
                    format!("xmlSearchNsByHref({href:?}) at type {}", (*c).type_),
                    pair.place(0, want),
                    pair.place(1, got),
                ));
            }
        }
    }
    out
}

/// `xmlDocGetRootElement`, `xmlGetIntSubset`, `xmlIsBlankNode` and
/// `xmlGetLineNo` against their Rust versions, for every node of the
/// document `xml` parses to with `options`: what was asked, C's answer
/// and ours (a node by its place).
pub(crate) fn small_helpers(xml: &[u8], options: c_int) -> Vec<(String, i64, i64)> {
    let pair = Pair::new(xml, None, options);
    // SAFETY: live documents and nodes.
    unsafe {
        let mut out = vec![
            (
                "xmlDocGetRootElement".to_string(),
                pair.index(0, sys::xmlDocGetRootElement(pair.c) as usize),
                pair.index(1, super::tree::doc_root_element(pair.ours) as usize),
            ),
            (
                "xmlGetIntSubset".to_string(),
                pair.index(0, sys::xmlGetIntSubset(pair.c) as usize),
                pair.index(1, super::tree::int_subset(pair.ours) as usize),
            ),
        ];
        for (c, o) in pair.walks(false, false) {
            let (c, o) = (node(c), node(o));
            let t = (*c).type_;
            out.push((
                format!("xmlIsBlankNode at type {t}"),
                i64::from(sys::xmlIsBlankNode(c)),
                i64::from(super::tree::is_blank_node(o)),
            ));
            out.push((
                format!("xmlGetLineNo at type {t}"),
                sys::xmlGetLineNo(c),
                super::tree::line_no(o),
            ));
        }
        out
    }
}

/// What was asked, C's answer and the port's.
pub(crate) type ContentCheck = (String, Option<Vec<u8>>, Option<Vec<u8>>);

/// `xmlNodeGetContent` at every node, and `xmlNodeListGetString(doc,
/// children, 1)` under every element and attribute, of the document `xml`
/// parses to with `options`, against the ports: what was asked, C's
/// answer and ours.
pub(crate) fn contents(xml: &[u8], options: c_int) -> Vec<ContentCheck> {
    let pair = Pair::new(xml, None, options);
    let mut out = Vec::new();
    for (c, o) in pair.walks(true, false) {
        // SAFETY: live nodes of the two documents.
        unsafe {
            if let (Item::Ns(cn), Item::Ns(on)) = (c, o) {
                out.push((
                    "xmlNodeGetContent of a namespace declaration".to_string(),
                    sys::take(sys::xmlNodeGetContent(cn.cast())),
                    super::tree::node_get_content(on.cast()),
                ));
                continue;
            }
            let (c, o) = (node(c), node(o));
            let t = (*c).type_;
            out.push((
                format!("xmlNodeGetContent at type {t}"),
                sys::take(sys::xmlNodeGetContent(c)),
                super::tree::node_get_content(o),
            ));
            if t == ffi::XML_ELEMENT_NODE || t == ffi::XML_ATTRIBUTE_NODE {
                out.push((
                    format!("xmlNodeListGetString under type {t}"),
                    sys::take(sys::xmlNodeListGetString(pair.c, (*c).children, 1)),
                    super::tree::node_list_get_string((*o).children),
                ));
            }
        }
    }
    out
}

/// The attribute lookups against their Rust versions on every element of
/// the document `xml` parses to: what was asked (prefixed "decl" when C
/// found a DTD declaration), C's answer and ours. A hit is compared by
/// its place.
pub(crate) fn props(xml: &[u8]) -> Vec<ContentCheck> {
    const NAMES: [&CStr; 8] = [c"x", c"y", c"d", c"i", c"lang", c"p:x", c"nope", c""];
    const NSES: [Option<&CStr>; 7] = [
        None,
        Some(c"urn:p"),
        Some(c"urn:q"),
        Some(c"urn:p3"),
        Some(c"urn:d"),
        Some(c"http://www.w3.org/XML/1998/namespace"),
        Some(c"urn:none"),
    ];
    let pair = Pair::new(xml, None, 0);
    let place = |side: usize, p: *mut ffi::xmlAttr| -> Option<Vec<u8>> {
        (!p.is_null()).then(|| pair.place(side, p as usize).into_bytes())
    };
    let mut out = Vec::new();
    for (c, o) in pair.walks(false, false) {
        let (c, o) = (node(c), node(o));
        // SAFETY: live nodes of the two documents.
        unsafe {
            let t = (*c).type_;
            for name in NAMES {
                let (cn, bn) = (name.as_ptr().cast::<u8>(), name.to_bytes());
                let want = sys::xmlHasProp(c, cn);
                let tag = |what: &str, hit: *mut ffi::xmlAttr| {
                    let decl = !hit.is_null() && (*hit).type_ != ffi::XML_ATTRIBUTE_NODE;
                    format!(
                        "{}{what}({name:?}) at type {t}",
                        if decl { "decl " } else { "" }
                    )
                };
                out.push((
                    tag("xmlHasProp", want),
                    place(0, want),
                    place(1, super::tree::has_prop(o, bn)),
                ));
                out.push((
                    tag("xmlGetProp", want),
                    sys::take(sys::xmlGetProp(c, cn)),
                    super::tree::get_prop(o, bn),
                ));
                out.push((
                    tag("xmlGetNoNsProp", ptr::null_mut()),
                    sys::take(sys::xmlGetNoNsProp(c, cn)),
                    super::tree::get_no_ns_prop(o, bn),
                ));
                for ns in NSES {
                    let cs = ns.map_or(ptr::null(), |s| s.as_ptr().cast::<u8>());
                    let bs = ns.map(CStr::to_bytes);
                    let want = sys::xmlHasNsProp(c, cn, cs);
                    let what = format!("xmlHasNsProp(.., {ns:?})");
                    out.push((
                        tag(&what, want),
                        place(0, want),
                        place(1, super::tree::has_ns_prop(o, bn, bs)),
                    ));
                    out.push((
                        tag(&format!("xmlGetNsProp(.., {ns:?})"), want),
                        sys::take(sys::xmlGetNsProp(c, cn, cs)),
                        super::tree::get_ns_prop(o, bn, bs),
                    ));
                }
            }
        }
    }
    out
}

/// `xmlNodeGetBase` against its Rust version for every node of the
/// document `xml` parses to (read at `url`; as an HTML document when
/// `html`), the content of its entity declarations included: what was
/// asked, C's answer and ours.
pub(crate) fn bases(xml: &[u8], url: Option<&CStr>, html: bool) -> Vec<ContentCheck> {
    let pair = Pair::new(xml, url, 0);
    // SAFETY: live documents and nodes.
    unsafe {
        if html {
            // The HTML branch reads only the document's type.
            (*pair.c).type_ = ffi::XML_HTML_DOCUMENT_NODE;
            (*pair.ours).type_ = ffi::XML_HTML_DOCUMENT_NODE;
        }
        let mut out = vec![(
            "the document alone".to_owned(),
            sys::take(sys::xmlNodeGetBase(pair.c, ptr::null())),
            super::tree::node_get_base(pair.ours, ptr::null()),
        )];
        // The entity declarations are reached through the DTD.
        for (c, o) in pair.walks(false, true) {
            let (c, o) = (node(c), node(o));
            let t = (*c).type_;
            out.push((
                format!("xmlNodeGetBase at type {t}"),
                sys::take(sys::xmlNodeGetBase(pair.c, c)),
                super::tree::node_get_base(pair.ours, o),
            ));
            out.push((
                format!("xmlNodeGetBase(NULL, ..) at type {t}"),
                sys::take(sys::xmlNodeGetBase(ptr::null(), c)),
                super::tree::node_get_base(ptr::null(), o),
            ));
        }
        out
    }
}
