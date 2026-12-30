// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! PHP's `ext/dom` for phprust: `DOMDocument` and friends, plus the
//! spec-compliant PHP 8.4 `Dom\*` API, on top of the system libxml2.
//!
//! The crate ports `ext/dom` closely. Node objects are [`Node`] handles
//! (one per libxml2 node, stored in the node's `_private` field like PHP
//! does); collections are [`NodeList`] / [`NamedNodeMap`]; documents keep
//! their state in a shared [`object::DocRef`]. Every class method is a Rust
//! method returning [`DomResult`], whose error is the exception PHP would
//! throw ([`DomError`]); warnings go through [`error::set_diagnostic_handler`]
//! (DOM's own) and `php_libxml::error` (libxml2's).
//!
//! The VM registers classes generically from [`classes::class_table`] and
//! calls into [`dispatch`].

pub mod chardata;
pub mod classes;
pub mod constants;
pub(crate) mod css;
pub mod dispatch;
pub mod document;
pub mod element;
pub mod error;
mod fast;
mod ffi;
pub mod host;
pub mod html;
pub(crate) mod html5_parser;
pub(crate) mod html5_serializer;
pub mod implementation;
pub mod inner_outer;
pub mod interop;
pub(crate) mod lexbor;
pub mod lists;
pub mod node;
pub(crate) mod ns;
pub mod object;
pub(crate) mod parse;
pub(crate) mod raw;
pub(crate) mod save;
pub mod stack;
pub mod tokenlist;
pub(crate) mod tree;
pub mod value;
pub mod xml_serializer;
pub mod xpath;

pub(crate) use chardata::attr;

pub use document::DocFlag;
pub use element::AdjacentPosition;
pub use error::{DomError, DomExceptionCode, DomResult};
pub use host::{DomHost, HostCallable, HostStream, NoHost, XPathArg, XPathReturn};
pub use implementation::Implementation;
pub use lists::{CollectionIter, IterKey, NamedNodeMap, NodeList, Offset};
pub use object::{is_raw_doc_read_only, is_raw_node_read_only, Node, READ_ONLY_NODE_MESSAGE};
pub use tokenlist::TokenList;
pub use tree::NodeOrString;
pub use value::{ArrayKey, DomValue, NamespaceInfo};
pub use xpath::{Restrict, XPath, XPathResult};

#[cfg(test)]
mod resync_tests {
    use super::*;
    use crate::dispatch::{
        call, call_static, construct, read_property, write_property, DomObject, PropRead,
    };
    use crate::host::HostStream;
    use std::io::Read;

    fn s(v: &str) -> DomValue {
        DomValue::Str(v.as_bytes().to_vec())
    }

    fn node_obj(v: DomValue) -> DomObject {
        match v {
            DomValue::Node(n) => DomObject::Node(n),
            other => panic!("expected node, got {other:?}"),
        }
    }

    fn as_str(v: DomValue) -> String {
        match v {
            DomValue::Str(b) => String::from_utf8(b).expect("utf8"),
            DomValue::Shared(b) => b.to_string_lossy(),
            other => panic!("expected str, got {other:?}"),
        }
    }

    fn prop(obj: &DomObject, name: &str) -> DomValue {
        match read_property(obj, name).expect("read prop") {
            PropRead::Value(v) => v,
            other => panic!("unexpected prop read: {other:?}"),
        }
    }

    #[test]
    fn html5_processing_instructions_parse_and_serialize() {
        let opts = DomValue::Int(0x20 | 0x2000); // LIBXML_NOERROR | LIBXML_HTML_NOIMPLIED
        let doc = node_obj(
            call_static(
                "Dom\\HTMLDocument",
                "createFromString",
                &[s("a<?b>c"), opts.clone()],
                &NoHost,
            )
            .unwrap(),
        );
        assert_eq!(
            as_str(call(&doc, "saveHtml", &[], &NoHost).unwrap()),
            "a<?b ?>c"
        );

        let doc2 = node_obj(
            call_static(
                "Dom\\HTMLDocument",
                "createFromString",
                &[s("x<?php echo 1; ?>y"), opts],
                &NoHost,
            )
            .unwrap(),
        );
        assert_eq!(
            as_str(call(&doc2, "saveHtml", &[], &NoHost).unwrap()),
            "x<?php echo 1; ?>y"
        );
    }

    #[test]
    fn html5_cloned_doc_inner_html_gh26109() {
        let doc = node_obj(
            call_static(
                "Dom\\HTMLDocument",
                "createFromString",
                &[
                    s("<!DOCTYPE html><html><body><p>x</p></body></html>"),
                    DomValue::Int(0x20),
                ],
                &NoHost,
            )
            .unwrap(),
        );
        let copy = node_obj(call(&doc, "cloneNode", &[DomValue::Bool(true)], &NoHost).unwrap());
        let div = node_obj(call(&copy, "createElement", &[s("div")], &NoHost).unwrap());
        write_property(&div, "innerHTML", &s("<a href=\"#\">t</a>")).unwrap();
        assert_eq!(as_str(prop(&div, "innerHTML")), "<a href=\"#\">t</a>");
    }

    #[test]
    fn html5_utf8_multichunk_streaming() {
        struct ChunkReader {
            chunks: Vec<Vec<u8>>,
            idx: usize,
        }
        impl Read for ChunkReader {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.idx >= self.chunks.len() {
                    return Ok(0);
                }
                let c = &self.chunks[self.idx];
                self.idx += 1;
                let n = c.len().min(buf.len());
                buf[..n].copy_from_slice(&c[..n]);
                Ok(n)
            }
        }
        struct ChunkHost(Vec<Vec<u8>>);
        impl DomHost for ChunkHost {
            fn is_subclass_of(&self, class: &str, base: &str) -> bool {
                crate::classes::is_subclass(class, base)
            }
            fn call(&self, _: &HostCallable, _: Vec<XPathArg>) -> Result<XPathReturn, DomError> {
                Ok(XPathReturn::Undef)
            }
            fn call_by_name(&self, _: &[u8], _: Vec<XPathArg>) -> Result<XPathReturn, DomError> {
                Ok(XPathReturn::Undef)
            }
            fn open_read_stream(&self, _path: &[u8]) -> Result<Option<HostStream>, DomError> {
                Ok(Some(HostStream {
                    reader: Box::new(ChunkReader {
                        chunks: self.0.clone(),
                        idx: 0,
                    }),
                    charset: None,
                    plain_file_path: None,
                }))
            }
        }

        // U+20AC split across 3 reads
        let host = ChunkHost(vec![
            b"<p>".to_vec(),
            vec![0xE2],
            vec![0x82],
            b"\xAC</p>".to_vec(),
        ]);
        let doc = node_obj(
            call_static(
                "Dom\\HTMLDocument",
                "createFromFile",
                &[s("utf8chunk://utf3"), DomValue::Int(0x20)],
                &host,
            )
            .unwrap(),
        );
        let p = node_obj(call(&doc, "querySelector", &[s("p")], &NoHost).unwrap());
        assert_eq!(
            as_str(prop(&p, "textContent")).as_bytes(),
            &[0xE2, 0x82, 0xAC]
        );

        // U+1F600 split across 4 reads
        let host4 = ChunkHost(vec![
            b"<p>".to_vec(),
            vec![0xF0],
            vec![0x9F],
            vec![0x98],
            b"\x80</p>".to_vec(),
        ]);
        let doc4 = node_obj(
            call_static(
                "Dom\\HTMLDocument",
                "createFromFile",
                &[s("utf8chunk://utf4b"), DomValue::Int(0x20)],
                &host4,
            )
            .unwrap(),
        );
        let p4 = node_obj(call(&doc4, "querySelector", &[s("p")], &NoHost).unwrap());
        assert_eq!(
            as_str(prop(&p4, "textContent")).as_bytes(),
            &[0xF0, 0x9F, 0x98, 0x80]
        );
    }

    #[test]
    fn html5_in_table_image_and_css_selectors() {
        let doc = node_obj(
            call_static(
                "Dom\\HTMLDocument",
                "createFromString",
                &[
                    s("<table><image src=x></table>"),
                    DomValue::Int(0x20 | 0x2000),
                ],
                &NoHost,
            )
            .unwrap(),
        );
        assert_eq!(
            as_str(call(&doc, "saveHtml", &[], &NoHost).unwrap()),
            "<img src=\"x\"><table></table>"
        );

        // :lexbor-contains() invalid argument throws SyntaxError
        let err = call(
            &doc,
            "querySelectorAll",
            &[s(":lexbor-contains(1)")],
            &NoHost,
        )
        .unwrap_err();
        assert_eq!(err.dom_code(), Some(DomExceptionCode::Syntax));
    }

    #[test]
    fn dtd_notation_adopt_and_entity_stale() {
        // Notation properties on Dom\Notation
        let doc = node_obj(
            call_static(
                "Dom\\XMLDocument",
                "createFromString",
                &[s("<!DOCTYPE r [<!NOTATION image PUBLIC \"-//Example//EN\" \"image.dat\"><!ELEMENT r EMPTY>]><r/>")],
                &NoHost,
            )
            .unwrap(),
        );
        let dt = node_obj(prop(&doc, "doctype"));
        let DomValue::NamedNodeMap(notations) = prop(&dt, "notations") else {
            panic!("expected NamedNodeMap");
        };
        let nota = DomObject::Node(notations.get_named_item(b"image").expect("notation"));
        assert_eq!(as_str(prop(&nota, "publicId")), "-//Example//EN");
        assert_eq!(as_str(prop(&nota, "systemId")), "image.dat");

        // adoptNode rejects DTD declarations with NotSupported (code 9)
        let target = node_obj(
            call_static(
                "Dom\\XMLDocument",
                "createFromString",
                &[s("<a/>")],
                &NoHost,
            )
            .unwrap(),
        );
        let DomValue::NodeList(children) = prop(&dt, "childNodes") else {
            panic!("expected NodeList");
        };
        let elem_decl = children.item(0).unwrap().unwrap();
        let err = call(&target, "adoptNode", &[DomValue::Node(elem_decl)], &NoHost).unwrap_err();
        assert_eq!(err.dom_code(), Some(DomExceptionCode::NotSupported));

        // entity_reference_stale_04
        let dom = DomObject::Node(Node::new_unbound("DOMDocument", "DOMDocument"));
        construct(&dom, &[], &NoHost).unwrap();
        call(
            &dom,
            "loadXML",
            &[s(
                "<!DOCTYPE foo [<!ENTITY foo \"bar\">]><foo attr=\"x&foo;y\">x&foo;y</foo>",
            )],
            &NoHost,
        )
        .unwrap();
        let dtd = prop(&dom, "doctype");
        call(&dom, "removeChild", &[dtd], &NoHost).unwrap();
        let root = node_obj(prop(&dom, "documentElement"));
        assert_eq!(as_str(prop(&root, "textContent")), "xy");
        assert_eq!(
            as_str(call(&root, "getAttribute", &[s("attr")], &NoHost).unwrap()),
            "xy"
        );
    }

    #[test]
    fn nodelist_unwrappable_child_throws_error() {
        let dom = DomObject::Node(Node::new_unbound("DOMDocument", "DOMDocument"));
        construct(&dom, &[], &NoHost).unwrap();
        call(
            &dom,
            "loadXML",
            &[s(
                "<!DOCTYPE r [<!ELEMENT r EMPTY><!ATTLIST r a CDATA \"x\"><!ENTITY e \"v\">]><r/>",
            )],
            &NoHost,
        )
        .unwrap();
        let dt = node_obj(prop(&dom, "doctype"));
        let DomValue::NodeList(list) = prop(&dt, "childNodes") else {
            panic!();
        };
        assert_eq!(list.item(0).unwrap().unwrap().builtin_class(), "DOMEntity");
        let err = list.item(1).unwrap_err();
        assert_eq!(err.message(), "Unsupported node type: 16");
        assert_eq!(list.item(2).unwrap().unwrap().builtin_class(), "DOMEntity");
    }

    #[test]
    fn gh25998_set_id_attribute_ns_null() {
        let doc = node_obj(
            call_static(
                "Dom\\XMLDocument",
                "createFromString",
                &[s("<r key=\"v\"/>")],
                &NoHost,
            )
            .unwrap(),
        );
        let root = node_obj(prop(&doc, "documentElement"));
        call(
            &root,
            "setIdAttributeNS",
            &[DomValue::Null, s("key"), DomValue::Bool(true)],
            &NoHost,
        )
        .unwrap();
        assert!(matches!(
            call(&doc, "getElementById", &[s("v")], &NoHost).unwrap(),
            DomValue::Node(_)
        ));
    }

    #[test]
    fn gh26108_insert_adjacent_self_and_gh26111_adopt_fragment() {
        // gh26108
        let dom = DomObject::Node(Node::new_unbound("DOMDocument", "DOMDocument"));
        construct(&dom, &[], &NoHost).unwrap();
        call(&dom, "loadXML", &[s("<r><a/></r>")], &NoHost).unwrap();
        let root = node_obj(prop(&dom, "documentElement"));
        let a = prop(&root, "firstChild");
        let a_obj = node_obj(a.clone());
        assert!(matches!(
            call(
                &a_obj,
                "insertAdjacentElement",
                &[s("beforebegin"), a.clone()],
                &NoHost
            )
            .unwrap(),
            DomValue::Node(_)
        ));
        assert!(matches!(
            call(
                &a_obj,
                "insertAdjacentElement",
                &[s("afterend"), a],
                &NoHost
            )
            .unwrap(),
            DomValue::Node(_)
        ));

        // gh26111
        let dst = node_obj(
            call_static(
                "Dom\\XMLDocument",
                "createFromString",
                &[s("<r/>")],
                &NoHost,
            )
            .unwrap(),
        );
        let adopted = {
            let src = node_obj(
                call_static(
                    "Dom\\HTMLDocument",
                    "createFromString",
                    &[s("<p>x</p>"), DomValue::Int(0x20)],
                    &NoHost,
                )
                .unwrap(),
            );
            let frag = node_obj(call(&src, "createDocumentFragment", &[], &NoHost).unwrap());
            let html_el = prop(&src, "documentElement");
            call(&frag, "appendChild", &[html_el], &NoHost).unwrap();
            call(
                &dst,
                "adoptNode",
                &[DomValue::Node(match frag {
                    DomObject::Node(n) => n,
                    _ => unreachable!(),
                })],
                &NoHost,
            )
            .unwrap()
        };
        let dst_root = node_obj(prop(&dst, "documentElement"));
        call(&dst_root, "appendChild", &[adopted], &NoHost).unwrap();
        let first = node_obj(prop(&dst_root, "firstChild"));
        assert_eq!(
            as_str(prop(&first, "namespaceURI")),
            "http://www.w3.org/1999/xhtml"
        );
    }

    #[test]
    fn xpath_read_only_guard_blocks_mutation_and_releases() {
        struct MutHost {
            doc: Node,
            saw_ro_error: std::cell::Cell<bool>,
            new_node_ok: std::cell::Cell<bool>,
        }
        impl DomHost for MutHost {
            fn is_subclass_of(&self, class: &str, base: &str) -> bool {
                crate::classes::is_subclass(class, base)
            }
            fn call(&self, _: &HostCallable, _: Vec<XPathArg>) -> Result<XPathReturn, DomError> {
                Ok(XPathReturn::Undef)
            }
            fn call_by_name(
                &self,
                _name: &[u8],
                _args: Vec<XPathArg>,
            ) -> Result<XPathReturn, DomError> {
                let root = self.doc.document_element().unwrap().unwrap();
                let first = root.first_child().unwrap().unwrap();
                let err = root.remove_child(&first).unwrap_err();
                if err.dom_code() == Some(DomExceptionCode::NoModificationAllowed)
                    && err.message() == READ_ONLY_NODE_MESSAGE
                {
                    self.saw_ro_error.set(true);
                }
                // Newly created detached node is still writable
                let span = self.doc.create_element(b"span", None).unwrap();
                if span.set_attribute(b"class", b"w").is_ok() {
                    self.new_node_ok.set(true);
                }
                Ok(XPathReturn::Bool(true))
            }
        }

        let dom = Node::new_unbound("DOMDocument", "DOMDocument");
        let dom_obj = DomObject::Node(dom.clone());
        construct(&dom_obj, &[], &NoHost).unwrap();
        call(&dom_obj, "loadXML", &[s("<root><a/><b/></root>")], &NoHost).unwrap();
        let xp = XPath::new(&dom, true).unwrap();
        xp.register_namespace(b"php", b"http://php.net/xpath")
            .unwrap();
        xp.register_php_functions(Restrict::All).unwrap();

        let host = MutHost {
            doc: dom.clone(),
            saw_ro_error: std::cell::Cell::new(false),
            new_node_ok: std::cell::Cell::new(false),
        };
        let _ = xp
            .eval(b"/root/*[php:function('cb')]", None, None, false, &host)
            .unwrap();
        assert!(host.saw_ro_error.get());
        assert!(host.new_node_ok.get());

        // Writable again after eval
        let root = dom.document_element().unwrap().unwrap();
        let first = root.first_child().unwrap().unwrap();
        root.remove_child(&first).unwrap();
        assert_eq!(
            as_str(call(&dom_obj, "saveXML", &[DomValue::Node(root)], &NoHost).unwrap()),
            "<root><b/></root>"
        );
    }
}
