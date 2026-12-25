// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2's own name validators and `QName` splitters, for
//! checking [`crate::port::tree`] against them.

use std::ffi::c_int;
use std::ptr;

use super::{c_string, ensure_init, opt_bytes, take_xml_string};
use crate::ffi;

macro_rules! validator {
    ($name:ident, $c:ident) => {
        pub(crate) fn $name(s: &[u8], space: bool) -> bool {
            ensure_init();
            let c = c_string(s);
            // SAFETY: valid C string.
            unsafe { ffi::$c(c.as_ptr().cast(), c_int::from(space)) == 0 }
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
        let local = take_xml_string(ffi::xmlSplitQName2(c.as_ptr().cast(), &raw mut prefix));
        let prefix = take_xml_string(prefix);
        local.map(|l| (prefix.unwrap_or_default(), l))
    }
}

/// `(prefix length, local)`.
pub(crate) fn split_qname3(s: &[u8]) -> Option<(usize, Vec<u8>)> {
    let c = c_string(s);
    let mut len: c_int = -1;
    // SAFETY: valid C string; the result points into it.
    unsafe {
        let local = opt_bytes(ffi::xmlSplitQName3(c.as_ptr().cast(), &raw mut len).cast())?;
        Some((usize::try_from(len).ok()?, local))
    }
}

/// A path from libxml2 and one from the port.
pub(crate) type PathPair = (Option<Vec<u8>>, Option<Vec<u8>>);

/// `xmlGetNodePath` and the port's [`super::tree::node_path`] for every
/// node of the document `xml` parses to: the document, each node below
/// it outside the DTD and entity references, attributes and their
/// children, and namespace declarations.
pub(crate) fn node_paths(xml: &[u8]) -> Vec<PathPair> {
    ensure_init();
    let len = c_int::try_from(xml.len()).unwrap_or(c_int::MAX);
    // SAFETY: the document is parsed, walked and freed here; every
    // pointer followed is a live node of it.
    unsafe {
        let doc = ffi::xmlReadMemory(xml.as_ptr().cast(), len, ptr::null(), ptr::null(), 0);
        assert!(!doc.is_null(), "unparsable test document");
        let mut out = Vec::new();
        let mut stack = vec![doc.cast::<ffi::xmlNode>()];
        while let Some(n) = stack.pop() {
            out.push((
                take_xml_string(ffi::xmlGetNodePath(n)),
                super::tree::node_path(n),
            ));
            let t = (*n).type_;
            if t == ffi::XML_ELEMENT_NODE {
                let mut a = (*n).properties;
                while !a.is_null() {
                    stack.push(a.cast());
                    a = (*a).next;
                }
                let mut ns = (*n).nsDef;
                while !ns.is_null() {
                    let decl = ns.cast::<ffi::xmlNode>();
                    out.push((
                        take_xml_string(ffi::xmlGetNodePath(decl)),
                        super::tree::node_path(decl),
                    ));
                    ns = (*ns).next;
                }
            }
            if t != ffi::XML_DTD_NODE && t != ffi::XML_ENTITY_REF_NODE {
                let mut c = (*n).children;
                while !c.is_null() {
                    stack.push(c);
                    c = (*c).next;
                }
            }
        }
        ffi::xmlFreeDoc(doc);
        out
    }
}

/// `xmlGetNsList` and the port's [`super::tree::ns_list`], as addresses,
/// for every node and attribute of the document `xml` parses to.
pub(crate) fn ns_lists(xml: &[u8]) -> Vec<(Vec<usize>, Vec<usize>)> {
    ensure_init();
    let len = c_int::try_from(xml.len()).unwrap_or(c_int::MAX);
    // SAFETY: the document is parsed, walked and freed here; the C list
    // is NULL-terminated and ours to free.
    unsafe {
        let doc = ffi::xmlReadMemory(xml.as_ptr().cast(), len, ptr::null(), ptr::null(), 0);
        assert!(!doc.is_null(), "unparsable test document");
        let mut out = Vec::new();
        let mut stack = vec![doc.cast::<ffi::xmlNode>()];
        while let Some(n) = stack.pop() {
            let list = ffi::xmlGetNsList(doc, n);
            let mut want = Vec::new();
            if !list.is_null() {
                let mut i = 0;
                while !(*list.add(i)).is_null() {
                    want.push(*list.add(i) as usize);
                    i += 1;
                }
                super::xml_free(list.cast());
            }
            let got = super::tree::ns_list(n)
                .into_iter()
                .map(|ns| ns as usize)
                .collect();
            out.push((want, got));
            let t = (*n).type_;
            if t == ffi::XML_ELEMENT_NODE {
                let mut a = (*n).properties;
                while !a.is_null() {
                    stack.push(a.cast());
                    a = (*a).next;
                }
            }
            if t != ffi::XML_DTD_NODE && t != ffi::XML_ENTITY_REF_NODE {
                let mut c = (*n).children;
                while !c.is_null() {
                    stack.push(c);
                    c = (*c).next;
                }
            }
        }
        ffi::xmlFreeDoc(doc);
        out
    }
}

/// One lookup: what was asked, libxml2's answer and the port's.
pub(crate) type NsSearch = (String, usize, usize);

/// `xmlSearchNs` and `xmlSearchNsByHref` against the ports, for every node
/// and attribute of the document `xml` parses to and a set of prefixes
/// and namespaces, `xml` and the XML namespace included.
pub(crate) fn ns_searches(xml: &[u8]) -> Vec<NsSearch> {
    const PREFIXES: [Option<&std::ffi::CStr>; 8] = [
        None,
        Some(c"p"),
        Some(c"q"),
        Some(c"p2"),
        Some(c"n"),
        Some(c"x"),
        Some(c"xml"),
        Some(c""),
    ];
    const HREFS: [&std::ffi::CStr; 7] = [
        c"urn:p",
        c"urn:q",
        c"urn:p3",
        c"urn:d",
        c"urn:n",
        c"urn:none",
        c"http://www.w3.org/XML/1998/namespace",
    ];
    ensure_init();
    let len = c_int::try_from(xml.len()).unwrap_or(c_int::MAX);
    // SAFETY: the document is parsed, walked and freed here.
    unsafe {
        let doc = ffi::xmlReadMemory(xml.as_ptr().cast(), len, ptr::null(), ptr::null(), 0);
        assert!(!doc.is_null(), "unparsable test document");
        let mut out = Vec::new();
        let mut stack = vec![doc.cast::<ffi::xmlNode>()];
        while let Some(n) = stack.pop() {
            for prefix in PREFIXES {
                let p = prefix.map_or(ptr::null(), |p| p.as_ptr().cast::<u8>());
                let want = ffi::xmlSearchNs(doc, n, p) as usize;
                let got = super::tree::search_ns(doc, n, p) as usize;
                out.push((
                    format!("xmlSearchNs({prefix:?}) at type {}", (*n).type_),
                    want,
                    got,
                ));
            }
            for href in HREFS {
                let h = href.as_ptr().cast::<u8>();
                let want = ffi::xmlSearchNsByHref(doc, n, h) as usize;
                let got = super::tree::search_ns_by_href(doc, n, h) as usize;
                out.push((
                    format!("xmlSearchNsByHref({href:?}) at type {}", (*n).type_),
                    want,
                    got,
                ));
            }
            let t = (*n).type_;
            if t == ffi::XML_ELEMENT_NODE {
                let mut a = (*n).properties;
                while !a.is_null() {
                    stack.push(a.cast());
                    a = (*a).next;
                }
            }
            // An entity reference's children are its entity declaration,
            // whose siblings and content can lead back to it: not a tree.
            if t != ffi::XML_DTD_NODE && t != ffi::XML_ENTITY_REF_NODE {
                let mut c = (*n).children;
                while !c.is_null() {
                    stack.push(c);
                    c = (*c).next;
                }
            }
        }
        ffi::xmlFreeDoc(doc);
        out
    }
}

/// `xmlDocGetRootElement`, `xmlGetIntSubset`, `xmlIsBlankNode` and
/// `xmlGetLineNo` against their Rust versions, for every node of the
/// document `xml` parses to with `options`: what was asked, C's answer
/// and ours.
pub(crate) fn small_helpers(xml: &[u8], options: c_int) -> Vec<(String, i64, i64)> {
    ensure_init();
    let len = c_int::try_from(xml.len()).unwrap_or(c_int::MAX);
    // SAFETY: the document is parsed, walked and freed here.
    unsafe {
        let doc = ffi::xmlReadMemory(xml.as_ptr().cast(), len, ptr::null(), ptr::null(), options);
        assert!(!doc.is_null(), "unparsable test document");
        let mut out = vec![
            (
                "xmlDocGetRootElement".to_string(),
                ffi::xmlDocGetRootElement(doc) as i64,
                super::tree::doc_root_element(doc) as i64,
            ),
            (
                "xmlGetIntSubset".to_string(),
                ffi::xmlGetIntSubset(doc) as i64,
                super::tree::int_subset(doc) as i64,
            ),
        ];
        let mut stack = vec![doc.cast::<ffi::xmlNode>()];
        while let Some(n) = stack.pop() {
            let t = (*n).type_;
            out.push((
                format!("xmlIsBlankNode at type {t}"),
                i64::from(ffi::xmlIsBlankNode(n)),
                i64::from(super::tree::is_blank_node(n)),
            ));
            out.push((
                format!("xmlGetLineNo at type {t}"),
                ffi::xmlGetLineNo(n),
                super::tree::line_no(n),
            ));
            if t == ffi::XML_ELEMENT_NODE {
                let mut a = (*n).properties;
                while !a.is_null() {
                    stack.push(a.cast());
                    a = (*a).next;
                }
            }
            if t != ffi::XML_DTD_NODE && t != ffi::XML_ENTITY_REF_NODE {
                let mut c = (*n).children;
                while !c.is_null() {
                    stack.push(c);
                    c = (*c).next;
                }
            }
        }
        ffi::xmlFreeDoc(doc);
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
    ensure_init();
    let len = c_int::try_from(xml.len()).unwrap_or(c_int::MAX);
    // SAFETY: the document is parsed, walked and freed here.
    unsafe {
        let doc = ffi::xmlReadMemory(xml.as_ptr().cast(), len, ptr::null(), ptr::null(), options);
        assert!(!doc.is_null(), "unparsable test document");
        let mut out = Vec::new();
        let mut stack = vec![doc.cast::<ffi::xmlNode>()];
        while let Some(n) = stack.pop() {
            let t = (*n).type_;
            out.push((
                format!("xmlNodeGetContent at type {t}"),
                take_xml_string(ffi::xmlNodeGetContent(n)),
                super::tree::node_get_content(n),
            ));
            if t == ffi::XML_ELEMENT_NODE || t == ffi::XML_ATTRIBUTE_NODE {
                out.push((
                    format!("xmlNodeListGetString under type {t}"),
                    take_xml_string(ffi::xmlNodeListGetString(doc, (*n).children, 1)),
                    super::tree::node_list_get_string((*n).children),
                ));
            }
            if t == ffi::XML_ELEMENT_NODE {
                let mut a = (*n).properties;
                while !a.is_null() {
                    stack.push(a.cast());
                    a = (*a).next;
                }
                let mut ns = (*n).nsDef;
                while !ns.is_null() {
                    let decl = ns.cast::<ffi::xmlNode>();
                    out.push((
                        "xmlNodeGetContent of a namespace declaration".to_string(),
                        take_xml_string(ffi::xmlNodeGetContent(decl)),
                        super::tree::node_get_content(decl),
                    ));
                    ns = (*ns).next;
                }
            }
            if t != ffi::XML_DTD_NODE && t != ffi::XML_ENTITY_REF_NODE {
                let mut c = (*n).children;
                while !c.is_null() {
                    stack.push(c);
                    c = (*c).next;
                }
            }
        }
        ffi::xmlFreeDoc(doc);
        out
    }
}

/// The attribute lookups against their Rust versions on every element of
/// the document `xml` parses to: what was asked (prefixed "decl" when C
/// found a DTD declaration), C's answer and ours. A hit is compared by
/// address.
pub(crate) fn props(xml: &[u8]) -> Vec<ContentCheck> {
    const NAMES: [&std::ffi::CStr; 8] = [c"x", c"y", c"d", c"i", c"lang", c"p:x", c"nope", c""];
    const NSES: [Option<&std::ffi::CStr>; 7] = [
        None,
        Some(c"urn:p"),
        Some(c"urn:q"),
        Some(c"urn:p3"),
        Some(c"urn:d"),
        Some(c"http://www.w3.org/XML/1998/namespace"),
        Some(c"urn:none"),
    ];
    fn addr(p: *mut ffi::xmlAttr) -> Option<Vec<u8>> {
        (!p.is_null()).then(|| (p as usize).to_le_bytes().to_vec())
    }
    ensure_init();
    let len = c_int::try_from(xml.len()).unwrap_or(c_int::MAX);
    // SAFETY: the document is parsed, walked and freed here.
    unsafe {
        let doc = ffi::xmlReadMemory(xml.as_ptr().cast(), len, ptr::null(), ptr::null(), 0);
        assert!(!doc.is_null(), "unparsable test document");
        let mut out = Vec::new();
        let mut stack = vec![doc.cast::<ffi::xmlNode>()];
        while let Some(n) = stack.pop() {
            let t = (*n).type_;
            for name in NAMES {
                let (cn, bn) = (name.as_ptr().cast::<u8>(), name.to_bytes());
                let want = ffi::xmlHasProp(n, cn);
                let tag = |what: &str, hit: *mut ffi::xmlAttr| {
                    let decl = !hit.is_null() && (*hit).type_ != ffi::XML_ATTRIBUTE_NODE;
                    format!(
                        "{}{what}({name:?}) at type {t}",
                        if decl { "decl " } else { "" }
                    )
                };
                out.push((
                    tag("xmlHasProp", want),
                    addr(want),
                    addr(super::tree::has_prop(n, bn)),
                ));
                out.push((
                    tag("xmlGetProp", want),
                    take_xml_string(ffi::xmlGetProp(n, cn)),
                    super::tree::get_prop(n, bn),
                ));
                out.push((
                    tag("xmlGetNoNsProp", ptr::null_mut()),
                    take_xml_string(ffi::xmlGetNoNsProp(n, cn)),
                    super::tree::get_no_ns_prop(n, bn),
                ));
                for ns in NSES {
                    let cs = ns.map_or(ptr::null(), |s| s.as_ptr().cast::<u8>());
                    let bs = ns.map(std::ffi::CStr::to_bytes);
                    let want = ffi::xmlHasNsProp(n, cn, cs);
                    let what = format!("xmlHasNsProp(.., {ns:?})");
                    out.push((
                        tag(&what, want),
                        addr(want),
                        addr(super::tree::has_ns_prop(n, bn, bs)),
                    ));
                    out.push((
                        tag(&format!("xmlGetNsProp(.., {ns:?})"), want),
                        take_xml_string(ffi::xmlGetNsProp(n, cn, cs)),
                        super::tree::get_ns_prop(n, bn, bs),
                    ));
                }
            }
            if t == ffi::XML_ELEMENT_NODE {
                let mut a = (*n).properties;
                while !a.is_null() {
                    stack.push(a.cast());
                    a = (*a).next;
                }
            }
            // An entity reference's children are its entity declaration,
            // whose siblings and content can lead back to it: not a tree.
            if t != ffi::XML_DTD_NODE && t != ffi::XML_ENTITY_REF_NODE {
                let mut c = (*n).children;
                while !c.is_null() {
                    stack.push(c);
                    c = (*c).next;
                }
            }
        }
        ffi::xmlFreeDoc(doc);
        out
    }
}

/// `xmlNodeGetBase` against its Rust version for every node of the
/// document `xml` parses to (read at `url`; as an HTML document when
/// `html`), the content of its entity declarations included: what was
/// asked, C's answer and ours.
pub(crate) fn bases(xml: &[u8], url: Option<&std::ffi::CStr>, html: bool) -> Vec<ContentCheck> {
    ensure_init();
    let len = c_int::try_from(xml.len()).unwrap_or(c_int::MAX);
    let u = url.map_or(ptr::null(), std::ffi::CStr::as_ptr);
    // SAFETY: the document is parsed, walked and freed here.
    unsafe {
        let doc = ffi::xmlReadMemory(xml.as_ptr().cast(), len, u, ptr::null(), 0);
        assert!(!doc.is_null(), "unparsable test document");
        if html {
            // The HTML branch reads only the document's type.
            (*doc).type_ = ffi::XML_HTML_DOCUMENT_NODE;
        }
        let mut out = vec![(
            "the document alone".to_owned(),
            take_xml_string(ffi::xmlNodeGetBase(doc, ptr::null())),
            super::tree::node_get_base(doc, ptr::null()),
        )];
        let mut stack = vec![doc.cast::<ffi::xmlNode>()];
        while let Some(n) = stack.pop() {
            let t = (*n).type_;
            out.push((
                format!("xmlNodeGetBase at type {t}"),
                take_xml_string(ffi::xmlNodeGetBase(doc, n)),
                super::tree::node_get_base(doc, n),
            ));
            out.push((
                format!("xmlNodeGetBase(NULL, ..) at type {t}"),
                take_xml_string(ffi::xmlNodeGetBase(ptr::null(), n)),
                super::tree::node_get_base(ptr::null(), n),
            ));
            if t == ffi::XML_ELEMENT_NODE {
                let mut a = (*n).properties;
                while !a.is_null() {
                    stack.push(a.cast());
                    a = (*a).next;
                }
            }
            // An entity reference's children are its entity declaration,
            // whose siblings and content can lead back to it: not a tree.
            // The declarations are reached through the DTD instead.
            if t != ffi::XML_ENTITY_REF_NODE {
                let mut c = (*n).children;
                while !c.is_null() {
                    stack.push(c);
                    c = (*c).next;
                }
            }
        }
        ffi::xmlFreeDoc(doc);
        out
    }
}
