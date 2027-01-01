// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The commonest property reads, answered straight from the tree: the name
//! is matched once, a string goes from the libxml2 node into the PHP string
//! without a copy in between, and the handle of a neighbouring node takes
//! its document from the handle it was reached from.

use php_runtime::ZStr;

use crate::ffi;
use crate::ns;
use crate::object::Node;
use crate::raw::{Ns, N};
use crate::tree;
use crate::value::DomValue;

/// A string value copied from the tree.
fn text(b: &[u8]) -> DomValue {
    DomValue::Shared(ZStr::from(b))
}

/// A nullable string value.
fn opt_text(s: Option<ZStr>) -> DomValue {
    s.map_or(DomValue::Null, DomValue::Shared)
}

/// `dom_node_get_node_name_attribute_or_element`.
fn qualified_name(n: N, uppercase: bool) -> ZStr {
    let name = n.name();
    match n.ns().and_then(Ns::prefix) {
        None if !uppercase => ZStr::from(name),
        None => ZStr::from_slice_mapped(name, <[u8]>::make_ascii_uppercase),
        Some(prefix) if !uppercase => ZStr::concat3(prefix, b":", name),
        Some(_) => ZStr::from(tree::qualified_name(n, true)),
    }
}

/// `php_dom_get_content_into_zval` into a PHP string.
fn content(n: N) -> Option<ZStr> {
    if n.is_text_like() || matches!(n.t(), ffi::XML_COMMENT_NODE | ffi::XML_PI_NODE) {
        return (!n.content_ptr().is_null()).then(|| ZStr::from(n.content()));
    }
    match tree::only_text(n) {
        Some(t) => Some(ZStr::from(t)),
        None => tree::get_content(n).map(ZStr::from),
    }
}

impl Node {
    /// Reads the property `name` as [`crate::dispatch::read_property`]
    /// does, or `None` for one it must read.
    ///
    /// What a program can see of a read is the value, the node objects
    /// made for it, an exception and a warning. The guard therefore takes:
    /// a handle bound to a node (an unbound one throws `Invalid State
    /// Error`); an element, attribute, character data, document or
    /// fragment node (reading an entity reference changes it first, and
    /// the declarations, the document type and the namespace node of
    /// `DOMXPath` have names, values and parents of their own); and the
    /// properties whose read neither fails nor reports anything for those.
    /// The built-in class of a bound handle follows from its node, so the
    /// node's type says which properties the object has. The value is new
    /// at each read, as in C, and a node's handle is the one it has.
    ///
    /// (Inlined, for a caller with a constant name to be left with that
    /// property's read alone.)
    #[must_use]
    #[inline(always)]
    #[allow(clippy::inline_always)]
    pub fn read_property_fast(&self, name: &[u8]) -> Option<DomValue> {
        let n = self.n()?;
        let t = n.t();
        let element = t == ffi::XML_ELEMENT_NODE;
        let attribute = t == ffi::XML_ATTRIBUTE_NODE;
        let chardata = n.is_text_like() || matches!(t, ffi::XML_COMMENT_NODE | ffi::XML_PI_NODE);
        let document = n.is_doc();
        if !(element || attribute || chardata || document || t == ffi::XML_DOCUMENT_FRAG_NODE) {
            return None;
        }
        if let Some(x) = self.read_node_fast(name) {
            return Some(x.map_or(DomValue::Null, DomValue::Node));
        }
        Some(match name {
            b"nodeType" => DomValue::Int(i64::from(t)),
            b"nodeName" => match t {
                ffi::XML_ELEMENT_NODE => DomValue::Shared(self.element_name(n)),
                ffi::XML_ATTRIBUTE_NODE => DomValue::Shared(qualified_name(n, false)),
                ffi::XML_TEXT_NODE => text(b"#text"),
                ffi::XML_COMMENT_NODE => text(b"#comment"),
                ffi::XML_CDATA_SECTION_NODE => text(b"#cdata-section"),
                _ => return None,
            },
            b"tagName" if element => DomValue::Shared(self.element_name(n)),
            b"nodeValue" if element && self.is_modern() => DomValue::Null,
            b"nodeValue" if element || attribute || chardata => opt_text(content(n)),
            b"textContent" if !document => DomValue::Shared(content(n).unwrap_or_else(ZStr::empty)),
            b"data" if chardata => DomValue::Shared(content(n).unwrap_or_else(ZStr::empty)),
            b"value" if attribute => DomValue::Shared(content(n).unwrap_or_else(ZStr::empty)),
            b"name" if attribute => {
                if self.is_modern() {
                    DomValue::Shared(qualified_name(n, false))
                } else {
                    text(n.name())
                }
            }
            b"localName" if element || attribute => text(n.name()),
            b"namespaceURI" if element || attribute => {
                n.ns().map_or(DomValue::Null, |ns| text(ns.href()))
            }
            b"documentElement" if document => {
                DomValue::opt_node(self.document_element().ok().flatten())
            }
            _ => return None,
        })
    }

    /// [`Node::read_property_fast`] of a property that is a node or null.
    #[must_use]
    #[inline(always)]
    #[allow(clippy::inline_always)]
    pub fn read_node_fast(&self, name: &[u8]) -> Option<Option<Node>> {
        let n = self.n()?;
        let t = n.t();
        let element = t == ffi::XML_ELEMENT_NODE;
        let attribute = t == ffi::XML_ATTRIBUTE_NODE;
        let chardata = n.is_text_like() || matches!(t, ffi::XML_COMMENT_NODE | ffi::XML_PI_NODE);
        let document = n.is_doc();
        if !(element || attribute || chardata || document || t == ffi::XML_DOCUMENT_FRAG_NODE) {
            return None;
        }
        let found = match name {
            b"parentNode" => n.parent(),
            b"parentElement" => n.parent().filter(|p| p.is_element()),
            b"firstChild" if !chardata => n.children(),
            b"lastChild" if !chardata => n.last(),
            b"firstChild" | b"lastChild" => None,
            b"previousSibling" => n.prev(),
            b"nextSibling" => n.next(),
            b"previousElementSibling" if element => n.prev_element(),
            b"nextElementSibling" if element => n.next_element(),
            b"firstElementChild" if element || document => n.child_iter().find(|c| c.is_element()),
            b"ownerDocument" if !document => Some(n.doc()?),
            _ => return None,
        };
        Some(found.map(|x| self.near(x)))
    }

    /// The qualified name of the element `n` (in capitals for an HTML
    /// element of an HTML document).
    fn element_name(&self, n: N) -> ZStr {
        qualified_name(n, self.is_modern() && ns::is_html_and_document_is_html(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::{call, call_static, construct, read_property, DomObject, PropRead};
    use crate::host::NoHost;

    /// Every node of the tree of `n`, attributes included.
    fn walk(n: &Node, out: &mut Vec<Node>) {
        out.push(n.clone());
        if let Ok(Some(map)) = n.attributes() {
            for i in 0..map.length() {
                out.extend(map.item(i).ok().flatten());
            }
        }
        // (An entity reference's child is the declaration.)
        if n.node_type().ok() == Some(5) {
            return;
        }
        let mut c = n.first_child().ok().flatten();
        while let Some(x) = c {
            walk(&x, out);
            c = x.next_sibling().ok().flatten();
        }
    }

    fn same(fast: &DomValue, general: &DomValue) -> bool {
        match (fast, general) {
            (DomValue::Null, DomValue::Null) => true,
            (DomValue::Int(a), DomValue::Int(b)) => a == b,
            (DomValue::Node(a), DomValue::Node(b)) => a == b,
            _ => fast.as_bytes().is_some() && fast.as_bytes() == general.as_bytes(),
        }
    }

    /// Compares the fast read of every property with the general one, for
    /// every node; the number of fast answers.
    fn compare(doc: &Node) -> usize {
        let mut nodes = Vec::new();
        walk(doc, &mut nodes);
        let mut answered = 0;
        for n in &nodes {
            let obj = DomObject::Node(n.clone());
            let handled = crate::classes::property_handlers(n.builtin_class());
            for name in [
                "nodeName",
                "nodeType",
                "nodeValue",
                "textContent",
                "tagName",
                "data",
                "value",
                "name",
                "localName",
                "namespaceURI",
                "parentNode",
                "parentElement",
                "firstChild",
                "lastChild",
                "previousSibling",
                "nextSibling",
                "previousElementSibling",
                "nextElementSibling",
                "firstElementChild",
                "ownerDocument",
                "documentElement",
                "childNodes",
                "nothing",
            ] {
                let Some(fast) = n.read_property_fast(name.as_bytes()) else {
                    continue;
                };
                answered += 1;
                assert!(handled.contains(&name), "{name} of {n:?}");
                match read_property(&obj, name) {
                    Ok(PropRead::Value(v)) => assert!(same(&fast, &v), "{name} of {n:?}"),
                    other => panic!("{name} of {n:?}: {other:?}"),
                }
            }
        }
        answered
    }

    fn bytes(s: &str) -> DomValue {
        DomValue::Str(s.as_bytes().to_vec())
    }

    const XML: &str = "<!DOCTYPE r [<!ENTITY e \"ent\"><!ATTLIST r d CDATA \"def\">]>\
        <r xmlns:p=\"urn:p\" a=\"1\" b=\"\" p:c=\"x&amp;y&e;\"><p:x>one</p:x><y/> t \
        <!--c--><![CDATA[cd]]><?pi data?><z>a<b>b</b>&e;c</z><y><![CDATA[q]]></y></r>";

    #[test]
    fn legacy_reads_agree_with_the_general_path() {
        let d = Node::new_unbound("DOMDocument", "DOMDocument");
        construct(&DomObject::Node(d.clone()), &[], &NoHost).expect("construct");
        let obj = DomObject::Node(d.clone());
        call(&obj, "loadXML", &[bytes(XML)], &NoHost).expect("loadXML");
        assert!(compare(&d) > 100);
    }

    #[test]
    fn modern_reads_agree_with_the_general_path() {
        for (class, src) in [
            ("Dom\\XMLDocument", XML),
            (
                "Dom\\HTMLDocument",
                "<!DOCTYPE html><p id=a CLASS=b>x<b>y</b><!--c--><svg viewBox=1><g/></svg>",
            ),
        ] {
            let args = [bytes(src), DomValue::Int(0x20)];
            let v = call_static(class, "createFromString", &args, &NoHost).expect(class);
            let d = v.as_node().expect("a document").clone();
            assert!(compare(&d) > 60, "{class}");
        }
    }

    #[test]
    fn an_unbound_handle_is_left_to_the_general_path() {
        let n = Node::new_unbound("DOMElement", "DOMElement");
        assert!(n.read_property_fast(b"nodeName").is_none());
    }
}
