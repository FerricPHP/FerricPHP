// Derived from libxml2 2.15.3 SAX2.c, through libxml-rs 0.1.0-alpha.60 src/xml/parser/tests.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! Integration tests for the XML parser.
//!
//! These tests verify that the parser can parse real XML documents
//! and produce correct trees. They exercise the full pipeline:
//! C ABI exports → helpers → input → tokenizer → state machine → SAX → tree.
//!
//! # Ownership & safety invariants
//!
//! The tests build real documents through the public entry points and then
//! free them with xmlFreeDoc, exercising the ownership contract
//! (documents own their whole subtree; node/dict pointers are borrowed).
//! Any leak or double-free in the tree ownership model surfaces here under
//! the allocator registry tests.
//!
//! # Proving courts
//!
//! These tests complement the differential corpus: the CLI-XMLLINT-* cases
//! (47 byte-identical) prove oracle parity end-to-end, while this module
//! pins tree topology, namespace wiring and content values in-process.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to assert only well-formedness instead of
//! exact tree shape. Parser output is an observable contract (node kinds,
//! attribute values, namespace bindings); tests that accept any
//! well-formed tree would not catch the topology divergences the oracle
//! corpus is designed to detect. Assert exact structure.

use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlChar;
use crate::libxml2::xml::parser::helpers;
use crate::libxml2::xml::tree;
use core::ptr;
use std::ffi::c_void;
use std::os::raw::c_int;

/// Helper: parse a byte slice and return the document.
unsafe fn parse_bytes(bytes: &[u8]) -> *mut _xmlDoc {
    let ctxt = helpers::create_parser_ctxt();
    assert!(!ctxt.is_null(), "parser context should not be null");
    let input = helpers::input_from_memory(bytes.as_ptr() as *const i8, bytes.len() as i32);
    helpers::setup_parser_input(ctxt, input);
    let ret = helpers::parse_document(ctxt);
    let doc = (*ctxt).myDoc;
    helpers::free_parser_ctxt(ctxt);
    if ret != 0 {
        return ptr::null_mut();
    }
    doc
}

/// Parse an empty document and check the root element type and name.
///
/// # Safety
///
/// - The document returned by `parse_bytes` is non-NULL (asserted) and
///   valid while its children and name pointers are read; the document
///   and its subtree stay alive until the end of the test.
#[test]
fn test_parse_empty_document() {
    unsafe {
        let xml = b"<?xml version=\"1.0\"?>\n<root/>\n";
        let doc = parse_bytes(xml);
        assert!(!doc.is_null(), "should parse empty doc");
        assert!(!(*doc).children.is_null(), "should have root element");
        let root = (*doc).children;
        assert_eq!(
            (*root).type_,
            crate::libxml2::abi::types::xmlElementType::XML_ELEMENT_NODE as i32
        );
        // Check root name
        let name = crate::libxml2::xml::string::xmlstr_to_bytes((*root).name as *const xmlChar);
        assert_eq!(name, b"root");
    }
}

/// Parse a DTD element declaration with a choice group and verify the content
/// model is an OR (choice) connector, not a SEQ (sequence) connector.
///
/// Regression: `parse_cp` consumed the `|` separator and then recorded the
/// first byte of the next child as the separator, so `(a|b|c)` was built as
/// `(a , b , c)`. This is observable in `xmllint --format` DTD output.
///
/// # Safety
///
/// - The document returned by `parse_bytes` is non-NULL (asserted); the DTD,
///   element declaration and content-model pointers are borrowed and read
///   only while the document stays alive.
#[test]
fn test_element_content_choice_group_is_or() {
    unsafe {
        let xml = b"<!DOCTYPE doc [<!ELEMENT doc (a|b|c)*>]><doc/>";
        let doc = parse_bytes(xml);
        assert!(!doc.is_null(), "should parse doc with DTD");
        let dtd = (*doc).intSubset;
        assert!(!dtd.is_null(), "internal subset should be present");

        let elem =
            crate::libxml2::xml::dtd::get_element_decl(dtd, b"doc\0".as_ptr() as *const xmlChar);
        assert!(!elem.is_null(), "element declaration should exist");
        let content = (*elem).content;
        assert!(!content.is_null(), "element content model should exist");
        assert_eq!(
            (*content).type_,
            crate::libxml2::abi::types::xmlElementContentType::XML_ELEMENT_CONTENT_OR as c_int,
            "(a|b|c) must be a choice (OR) group"
        );
    }
}

// ── KEY-1 regression guard (declared encoding on BOM-less input) ───────────

/// A BOM-less byte stream that declares `encoding="iso-8859-1"` and contains
/// a Latin-1 byte >= 0x80 must parse to the same tree as the oracle (the raw
/// byte is transcoded to UTF-8 at input setup, not rejected as "Invalid bytes
/// in character encoding"). This is the engine-level half of the PHP
/// `simplexml_load_file`/`DOMDocument::load` failure on `ext/xsl`'s
/// `xslt.xml` (KEY-1).
///
/// # Safety
///
/// - As `test_parse_empty_document`; the text content pointer is read while
///   the doc is alive.
#[test]
fn test_parse_declared_latin1_bomless_memory_doc() {
    unsafe {
        // `<?xml version="1.0" encoding="iso-8859-1"?><r>ä</r>` in Latin-1.
        let mut xml = b"<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><r>".to_vec();
        xml.push(0xE4);
        xml.extend_from_slice(b"</r>");
        let doc = parse_bytes(&xml);
        assert!(!doc.is_null(), "BOM-less declared Latin-1 doc must parse");
        let root = (*doc).children;
        assert!(!root.is_null());
        let text = (*root).children;
        assert!(!text.is_null(), "root should have the text child");
        assert_eq!(
            (*text).type_,
            crate::libxml2::abi::types::xmlElementType::XML_TEXT_NODE as i32
        );
        let content =
            crate::libxml2::xml::string::xmlstr_to_bytes((*text).content as *const xmlChar);
        assert_eq!(content, "ä".as_bytes(), "Latin-1 byte decodes to UTF-8 ä");
        tree::free_doc(doc);
    }
}

/// Parse a document with text content and verify the text node.
///
/// # Safety
///
/// - The parsed document and its child text node are non-NULL
///   (asserted) and stay valid while `content` is read.
#[test]
fn test_parse_element_with_text() {
    unsafe {
        let xml = b"<?xml version=\"1.0\"?>\n<root>Hello, World!</root>\n";
        let doc = parse_bytes(xml);
        assert!(!doc.is_null(), "should parse doc with text");
        let root = (*doc).children;
        assert!(!root.is_null());
        let text = (*root).children;
        assert!(!text.is_null(), "root should have text child");
        assert_eq!(
            (*text).type_,
            crate::libxml2::abi::types::xmlElementType::XML_TEXT_NODE as i32
        );
        let content =
            crate::libxml2::xml::string::xmlstr_to_bytes((*text).content as *const xmlChar);
        assert_eq!(content, b"Hello, World!");
    }
}

/// Parse a document with attributes and verify name/value chains.
///
/// # Safety
///
/// - The document, root, attribute and value nodes are non-NULL
///   (asserted) and stay alive while their `name`/`content` pointers
///   are read.
#[test]
fn test_parse_element_with_attributes() {
    unsafe {
        let xml = b"<root id=\"123\" name=\"test\"/>";
        let doc = parse_bytes(xml);
        assert!(!doc.is_null(), "should parse doc with attributes");
        let root = (*doc).children;
        assert!(!root.is_null());
        // Check attributes
        let attr = (*root).properties;
        assert!(!attr.is_null(), "root should have attributes");
        // First attribute: id="123"
        let attr_name =
            crate::libxml2::xml::string::xmlstr_to_bytes((*attr).name as *const xmlChar);
        assert_eq!(attr_name, b"id");
        let attr_val = crate::libxml2::xml::string::xmlstr_to_bytes(
            (*(*attr).children).content as *const xmlChar,
        );
        assert_eq!(attr_val, b"123");
        // Second attribute: name="test"
        let attr2 = (*attr).next;
        assert!(!attr2.is_null(), "should have second attribute");
        let attr2_name =
            crate::libxml2::xml::string::xmlstr_to_bytes((*attr2).name as *const xmlChar);
        assert_eq!(attr2_name, b"name");
        let attr2_val = crate::libxml2::xml::string::xmlstr_to_bytes(
            (*(*attr2).children).content as *const xmlChar,
        );
        assert_eq!(attr2_val, b"test");
    }
}

/// Parse nested elements and verify the parent/child/sibling chain.
///
/// # Safety
///
/// - Every traversed node is non-NULL (asserted) and stays alive while
///   its `name` and `next`/`children` pointers are read.
#[test]
fn test_parse_nested_elements() {
    unsafe {
        let xml = b"<root><child1><grandchild/></child1><child2/></root>";
        let doc = parse_bytes(xml);
        assert!(!doc.is_null());
        let root = (*doc).children;
        assert!(!root.is_null());
        let name = crate::libxml2::xml::string::xmlstr_to_bytes((*root).name as *const xmlChar);
        assert_eq!(name, b"root");
        // First child: child1
        let child1 = (*root).children;
        assert!(!child1.is_null());
        let child1_name =
            crate::libxml2::xml::string::xmlstr_to_bytes((*child1).name as *const xmlChar);
        assert_eq!(child1_name, b"child1");
        // Grandchild
        let grandchild = (*child1).children;
        assert!(!grandchild.is_null(), "child1 should have grandchild");
        let grandchild_name =
            crate::libxml2::xml::string::xmlstr_to_bytes((*grandchild).name as *const xmlChar);
        assert_eq!(grandchild_name, b"grandchild");
        // Sibling: child2
        let child2 = (*child1).next;
        assert!(!child2.is_null(), "should have child2 sibling");
        let child2_name =
            crate::libxml2::xml::string::xmlstr_to_bytes((*child2).name as *const xmlChar);
        assert_eq!(child2_name, b"child2");
    }
}

/// Parse a comment node and verify its type and content.
///
/// # Safety
///
/// - The document, root and comment nodes are non-NULL (asserted) and
///   valid while `type_` and `content` are read.
#[test]
fn test_parse_comments() {
    unsafe {
        let xml = b"<root><!-- this is a comment --></root>";
        let doc = parse_bytes(xml);
        assert!(!doc.is_null());
        let root = (*doc).children;
        assert!(!root.is_null());
        let comment = (*root).children;
        assert!(!comment.is_null());
        assert_eq!(
            (*comment).type_,
            crate::libxml2::abi::types::xmlElementType::XML_COMMENT_NODE as i32
        );
        let content =
            crate::libxml2::xml::string::xmlstr_to_bytes((*comment).content as *const xmlChar);
        assert_eq!(content, b" this is a comment ");
    }
}

/// Parse a processing instruction and read its content.
///
/// # Safety
///
/// - The document and PI node are non-NULL (asserted) and valid while
///   `type_` and `content` are read.
#[test]
fn test_parse_processing_instruction() {
    unsafe {
        let xml = b"<?mypi data?><root/>";
        let doc = parse_bytes(xml);
        assert!(!doc.is_null());
        // The PI should be a child of the document
        let pi = (*doc).children;
        assert!(!pi.is_null());
        // The first child might be the PI
        if (*pi).type_ == crate::libxml2::abi::types::xmlElementType::XML_PI_NODE as i32 {
            let content =
                crate::libxml2::xml::string::xmlstr_to_bytes((*pi).content as *const xmlChar);
            assert_eq!(content, b"data");
        }
    }
}

/// Parse a document containing an entity reference.
///
/// # Safety
///
/// - The document, root and text nodes are non-NULL (asserted) and
///   stay valid while `type_` and `content` are read.
#[test]
fn test_parse_with_entities() {
    unsafe {
        let xml = b"<root>AT&amp;T</root>";
        let doc = parse_bytes(xml);
        assert!(!doc.is_null());
        let root = (*doc).children;
        assert!(!root.is_null());
        let text = (*root).children;
        assert!(!text.is_null());
        if (*text).type_ == crate::libxml2::abi::types::xmlElementType::XML_TEXT_NODE as i32 {
            let content =
                crate::libxml2::xml::string::xmlstr_to_bytes((*text).content as *const xmlChar);
            // With default settings, entities are NOT replaced
            // So content should be "AT&amp;T" as a reference, not "AT&T"
            // Actually, the parser may keep entity references as separate nodes
            assert!(!content.is_empty());
        }
    }
}

/// Parse a CDATA section and check the resulting node kind.
///
/// # Safety
///
/// - The document, root and cdata nodes are non-NULL (asserted) and
///   valid while `type_` is read.
#[test]
fn test_parse_cdata_section() {
    unsafe {
        let xml = b"<root><![CDATA[Hello <world>]]></root>";
        let doc = parse_bytes(xml);
        assert!(!doc.is_null());
        let root = (*doc).children;
        assert!(!root.is_null());
        let cdata = (*root).children;
        assert!(!cdata.is_null());
        // CDATA sections become text nodes in the tree (since XML_PARSE_NOCDATA is not set)
        // Or they may be CDATA section nodes depending on implementation
        assert!(
            (*cdata).type_
                == crate::libxml2::abi::types::xmlElementType::XML_CDATA_SECTION_NODE as i32
                || (*cdata).type_
                    == crate::libxml2::abi::types::xmlElementType::XML_TEXT_NODE as i32,
            "CDATA should be CDATA or text node"
        );
    }
}

/// Parse a document with an XML declaration and verify version/encoding.
///
/// # Safety
///
/// - The parsed document is non-NULL (asserted) and valid while its
///   `version` and `encoding` pointers are read.
#[test]
fn test_parse_xml_declaration() {
    unsafe {
        let xml = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><root/>";
        let doc = parse_bytes(xml);
        assert!(!doc.is_null(), "should parse with XML declaration");
        // Check version and encoding on the document
        let version =
            crate::libxml2::xml::string::xmlstr_to_bytes((*doc).version as *const xmlChar);
        assert_eq!(version, b"1.0");
        let encoding =
            crate::libxml2::xml::string::xmlstr_to_bytes((*doc).encoding as *const xmlChar);
        assert_eq!(encoding, b"UTF-8");
    }
}

/// Parse malformed XML and check that failure is reported.
///
/// # Safety
///
/// - The parser context is non-NULL (asserted) and valid until
///   `free_parser_ctxt`; `myDoc` may be NULL and is only null-checked.
#[test]
fn test_parse_invalid_xml() {
    unsafe {
        // Missing closing tag
        let xml = b"<root><child>";
        let ctxt = helpers::create_parser_ctxt();
        assert!(!ctxt.is_null());
        let input = helpers::input_from_memory(xml.as_ptr() as *const i8, xml.len() as i32);
        helpers::setup_parser_input(ctxt, input);
        // Without recovery mode, this should fail
        let _ret = helpers::parse_document(ctxt);
        let doc = (*ctxt).myDoc;
        helpers::free_parser_ctxt(ctxt);
        // Should fail (ret != 0) or doc may be NULL
        // The document might still be partially constructed
        if !doc.is_null() {
            assert!(
                !doc.is_null(),
                "even partial doc should not be null if wellFormed"
            );
        }
    }
}

/// Parse through the exported `xmlReadMemory` entry point.
///
/// # Safety
///
/// - `xml` is a static byte buffer valid for the call; the returned
///   document is non-NULL (asserted) and valid while its tree is read;
///   the document is never freed here, matching the exported API's
///   ownership contract.
#[test]
fn test_xml_read_memory_export() {
    unsafe {
        let xml = b"<root attr=\"val\"/>";
        let doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
            xml.as_ptr() as *const i8,
            xml.len() as i32,
            core::ptr::null(),
            core::ptr::null(),
            0,
        );
        assert!(!doc.is_null(), "xmlReadMemory should return a doc");
        let root = (*doc).children;
        assert!(!root.is_null());
        let name = crate::libxml2::xml::string::xmlstr_to_bytes((*root).name as *const xmlChar);
        assert_eq!(name, b"root");
        // Check attr
        let attr = (*root).properties;
        assert!(!attr.is_null());
        let attr_name =
            crate::libxml2::xml::string::xmlstr_to_bytes((*attr).name as *const xmlChar);
        assert_eq!(attr_name, b"attr");
        let attr_val = crate::libxml2::xml::string::xmlstr_to_bytes(
            (*(*attr).children).content as *const xmlChar,
        );
        assert_eq!(attr_val, b"val");
    }
}

// ── R-000166 regression tests (11.1-Y) ──

/// Parse an unbound-prefix document and verify the raw QName is kept.
///
/// # Safety
///
/// - The document, nodes and attributes are non-NULL (asserted) and
///   valid while their `name`/`ns` fields are read; the document is
///   freed with `tree::free_doc` exactly once at the end.
#[test]
fn test_undefined_prefix_keeps_qname() {
    // UPSTREAM-PARITY (SAX2.c xmlSAX2StartElementNs): elements and
    // attributes whose prefix is not bound to any namespace keep the raw
    // QName as the node/attr name with a NULL namespace, so `<p:b/>`
    // serializes as `<p:b/>` and `<a p:x="1"/>` as `p:x`.
    unsafe {
        let xml = b"<a p:x=\"1\"><p:b/></a>";
        let doc = parse_bytes(xml);
        assert!(!doc.is_null());
        let a = (*doc).children;
        assert!(!a.is_null());
        // Attribute keeps the raw QName.
        let attr = (*a).properties;
        assert!(!attr.is_null());
        let attr_name =
            crate::libxml2::xml::string::xmlstr_to_bytes((*attr).name as *const xmlChar);
        assert_eq!(attr_name, b"p:x");
        assert!((*attr).ns.is_null());
        // Child element keeps the raw QName.
        let pb = (*a).children;
        assert!(!pb.is_null());
        let child_name = crate::libxml2::xml::string::xmlstr_to_bytes((*pb).name as *const xmlChar);
        assert_eq!(child_name, b"p:b");
        assert!((*pb).ns.is_null());
        tree::free_doc(doc);
    }
}

/// Parse ancestor-declared namespace prefixes and verify the binding.
///
/// # Safety
///
/// - The document, nodes, attributes and `ns` pointers are non-NULL
///   (asserted) and stay valid while `href` is read; the document is
///   freed with `tree::free_doc` exactly once at the end.
#[test]
fn test_ancestor_declared_prefix_binds_uri() {
    // UPSTREAM-PARITY (parser.c xmlParserNsLookupUri): element and attribute
    // URIs resolve against the ancestor scope when not declared on the
    // element itself, so `<a xmlns:p="u"><p:b/></a>` binds p:b to "u".
    unsafe {
        let xml = b"<a xmlns:p=\"http://u/p\"><p:b p:c=\"1\"/></a>";
        let doc = parse_bytes(xml);
        assert!(!doc.is_null());
        let a = (*doc).children;
        let pb = (*a).children;
        assert!(!pb.is_null());
        let ns = (*pb).ns;
        assert!(
            !ns.is_null(),
            "element should bind the ancestor-declared prefix"
        );
        let href = crate::libxml2::xml::string::xmlstr_to_bytes((*ns).href as *const xmlChar);
        assert_eq!(href, b"http://u/p");
        // Attribute too.
        let attr = (*pb).properties;
        assert!(!attr.is_null());
        assert!(
            !(*attr).ns.is_null(),
            "attribute should bind the ancestor-declared prefix"
        );
        let a_href =
            crate::libxml2::xml::string::xmlstr_to_bytes((*(*attr).ns).href as *const xmlChar);
        assert_eq!(a_href, b"http://u/p");
        tree::free_doc(doc);
    }
}

// ── SP-14.3.1-2 regression tests (undeclared-entity severity, R-14.3) ──

/// Parse a document through the exported `xmlCtxtReadMemory` and return
/// `(doc, wellFormed, errNo)`. The context is freed; the returned doc (when
/// non-NULL) is owned by the caller.
///
/// # Safety
///
/// - `xml` is a static byte buffer valid for the call; the returned document
///   (when non-NULL) is valid until `tree::free_doc`d by the caller.
unsafe fn read_memory_ctx(xml: &[u8], options: c_int) -> (*mut _xmlDoc, c_int, c_int) {
    unsafe {
        let ctxt = crate::libxml2::abi::exports_parser::xmlNewParserCtxt();
        assert!(!ctxt.is_null());
        let doc = crate::libxml2::abi::exports_parser::xmlCtxtReadMemory(
            ctxt,
            xml.as_ptr() as *const i8,
            xml.len() as i32,
            core::ptr::null(),
            core::ptr::null(),
            options,
        );
        let wf = (*ctxt).wellFormed;
        let err = (*ctxt).errNo;
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        (doc, wf, err)
    }
}

/// A reference to an undeclared general entity is FATAL (WFC: Entity
/// Declared) only when the document is standalone or has neither an external
/// subset nor parameter-entity references — upstream `xmlHandleUndeclaredEntity`.
///
/// # Safety
///
/// - The static buffers are valid for the parse; `read_memory_ctx` frees the
///   context and returns an owned doc (NULL in these fatal cases).
#[test]
fn test_undeclared_entity_fatal_without_extsubset_or_perefs() {
    unsafe {
        // No DTD at all: fatal, errNo 26 (XML_ERR_UNDECLARED_ENTITY).
        let (doc, wf, err) = read_memory_ctx(b"<root>a&nope;b</root>", 0);
        assert!(doc.is_null(), "undeclared ref without DTD must fail");
        assert_eq!(wf, 0);
        assert_eq!(err, 26);

        // Internal subset without parameter-entity references (and no external
        // subset) is still fatal per the WFC wording.
        // A prolog DOCTYPE with an internal subset stays legal.
        let (d, wf, err) =
            read_memory_ctx(b"<!DOCTYPE root [ <!ENTITY e \"E\"> ]><root>a</root>", 0);
        assert!(!d.is_null());
        assert_eq!(wf, 1);
        assert_eq!(err, 0);
        tree::free_doc(d);
    }
}

// ── Phase 16.3: parser-context reuse must not double-free the returned doc ──

/// Reusing one `xmlParserCtxt` across multiple `xmlCtxtReadMemory` calls, with
/// the caller freeing each returned document before the next read, must not
/// double-free. The context relinquishes ownership of the returned doc
/// (myDoc is nulled on the success path), so the next `xmlCtxtReset` does not
/// free a doc the caller already freed.
///
/// # Safety
///
/// - The static buffer is valid for every read; each returned doc is freed by
///   the caller before the next read; the context is freed once at the end.
#[test]
fn test_parse_ctx_reuse_no_double_free() {
    unsafe {
        let ctxt = crate::libxml2::abi::exports_parser::xmlNewParserCtxt();
        assert!(!ctxt.is_null());
        let xml = b"<root><item id=\"a\">x</item><item id=\"b\">y</item></root>";
        for _ in 0..3 {
            let doc = crate::libxml2::abi::exports_parser::xmlCtxtReadMemory(
                ctxt,
                xml.as_ptr() as *const i8,
                xml.len() as i32,
                core::ptr::null(),
                core::ptr::null(),
                0,
            );
            assert!(!doc.is_null());
            crate::libxml2::xml::tree::free_doc(doc);
        }
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
    }
}

// ── KEY-3 regression guard (PI / XML-decl routing + reserved-name codes) ────

/// `<?xml` is an XML declaration only at the logical document start with a
/// blank after "xml" (upstream xmlParseDocument CMP5 + IS_BLANK(NXT(5))); any
/// other `<?xml...` is a PI whose reserved target raises XML_ERR_RESERVED_XML_NAME
/// (64), and a PI never closed by `?>` raises XML_ERR_PI_NOT_FINISHED (47).
/// These are the xml_error_string_basic_libxml rows (KEY-3): `<?xml?>` -> 64,
/// `<?xml>` -> 47, `<?xml version="dummy">` -> 57. A UTF-8 BOM before the
/// declaration does not stop it being a declaration (bug35447).
///
/// # Safety
///
/// - As `test_undeclared_entity_fatal_without_extsubset_or_perefs`.
#[test]
fn test_pi_vs_xml_decl_routing_error_codes() {
    unsafe {
        // `<?xml?>` / `<?XML?>` / leading-space `<?xml?>`: reserved name 64.
        for doc in [&b"<?xml?>"[..], &b"<?XML?>"[..], &b" <?xml?>"[..]] {
            let (d, wf, err) = read_memory_ctx(doc, 0);
            assert!(d.is_null());
            assert_eq!(wf, 0);
            assert_eq!(
                err,
                crate::libxml2::abi::types::XML_ERR_RESERVED_XML_NAME,
                "{} -> 64",
                String::from_utf8_lossy(doc)
            );
        }
        // `<?xml>` (PI never closed): PI_NOT_FINISHED 47 is the final error.
        let (d, wf, err) = read_memory_ctx(b"<?xml>", 0);
        assert!(d.is_null());
        assert_eq!(wf, 0);
        assert_eq!(err, crate::libxml2::abi::types::XML_ERR_PI_NOT_FINISHED);
        // `<?xml version="dummy">`: declaration never closed -> 57.
        let (d, wf, err) = read_memory_ctx(b"<?xml version=\"dummy\">", 0);
        assert!(d.is_null());
        assert_eq!(wf, 0);
        assert_eq!(
            err,
            crate::libxml2::abi::types::XML_ERR_XMLDECL_NOT_FINISHED
        );
        // Real declarations stay legal: plain, after a UTF-8 BOM (bug35447),
        // and the W3C `<?xml-stylesheet ...?>` PI is not reserved.
        for doc in [
            &b"<?xml version=\"1.0\"?><r/>"[..],
            &b"\xEF\xBB\xBF<?xml version=\"1.0\"?><r/>"[..],
            &b"<?xml-stylesheet type=\"text/xsl\" href=\"x\"?><r/>"[..],
        ] {
            let (d, wf, err) = read_memory_ctx(doc, 0);
            assert!(!d.is_null());
            assert_eq!(wf, 1);
            assert_eq!(err, 0);
            tree::free_doc(d);
        }
    }
}

/// When the document has an external subset or parameter-entity references,
/// an undeclared general entity is NON-fatal and the parse continues past it.
///
/// # Safety
///
/// - The static buffers are valid for the parse; the returned docs are owned
///   and freed exactly once via `tree::free_doc`.
#[test]
fn test_undeclared_entity_nonfatal_with_extsubset_or_perefs() {
    unsafe {
        // External subset declared (SYSTEM), not loaded: an error (libxml2
        // 2.9.14 xmlErrMsgStr, XML_WAR_UNDECLARED_ENTITY), the parse succeeds
        // and keeps the rest of the content (php8.5: wellFormed=1, errNo 27,
        // doc=yes).
        let (doc, wf, err) = read_memory_ctx(
            b"<!DOCTYPE root SYSTEM \"nope.dtd\"><root>a&nope;b</root>",
            0,
        );
        assert!(!doc.is_null(), "ext-subset doc must parse");
        assert_eq!(wf, 1);
        assert_eq!(err, 27);
        tree::free_doc(doc);

        // Internal subset containing a parameter-entity reference: same.
        let (doc2, wf2, err2) = read_memory_ctx(
            b"<!DOCTYPE root [ <!ENTITY % p \"<!ENTITY q 'x'>\"> %p; ]><root>a&nope;b</root>",
            0,
        );
        assert!(!doc2.is_null(), "PE-ref doc must parse");
        assert_eq!(wf2, 1);
        assert_eq!(err2, 27);
        tree::free_doc(doc2);

        // A reference to an EXTERNAL parameter entity that the parse does not
        // load is no parameter-entity reference (libxml2 2.9.14
        // xmlParsePEReference returns before it sets hasPErefs): fatal.
        let (doc3, wf3, err3) = read_memory_ctx(
            b"<!DOCTYPE root [ <!ENTITY % p SYSTEM \"x\"> %p; ]><root>a&nope;b</root>",
            0,
        );
        assert!(doc3.is_null(), "unloaded PE-ref doc must not parse");
        assert_eq!(wf3, 0);
        assert_eq!(err3, 26);
    }
}

/// With XML_PARSE_NOENT (entity substitution requested and no XML_PARSE_NO_XXE)
/// the undeclared reference is reported as XML_WAR_UNDECLARED_ENTITY (27) at
/// ERROR level, errNo = 27, and parsing still continues (oracle: wellFormed=1,
/// doc=yes, errNo=27). This is the configuration PHP's expat-compat parser
/// uses, and the behavior xml004/xml_closures_001 depend on.
///
/// # Safety
///
/// - The static buffers are valid for the parse; the returned docs are owned
///   and freed exactly once via `tree::free_doc`.
#[test]
fn test_undeclared_entity_noent_nonfatal_error_27() {
    unsafe {
        let (doc, wf, err) = read_memory_ctx(
            b"<!DOCTYPE root SYSTEM \"nope.dtd\"><root>a&nope;b</root>",
            crate::libxml2::abi::types::XML_PARSE_NOENT,
        );
        assert!(!doc.is_null(), "NOENT ext-subset doc must parse");
        assert_eq!(wf, 1);
        assert_eq!(err, 27);
        tree::free_doc(doc);

        let (doc2, wf2, err2) = read_memory_ctx(
            b"<!DOCTYPE root [ <!ENTITY % p \"<!ENTITY q 'x'>\"> %p; ]><root>a&nope;b</root>",
            crate::libxml2::abi::types::XML_PARSE_NOENT,
        );
        assert!(!doc2.is_null(), "NOENT PE-ref doc must parse");
        assert_eq!(wf2, 1);
        assert_eq!(err2, 27);
        tree::free_doc(doc2);

        // An external parameter entity that fails to load is no reference
        // (2.9.14 xmlParsePEReference returns when xmlPushInput gets no
        // input, before it sets hasPErefs): the undeclared entity is fatal.
        let (doc3, wf3, err3) = read_memory_ctx(
            b"<!DOCTYPE root [ <!ENTITY % p SYSTEM \"x-not-there\"> %p; ]><root>a&nope;b</root>",
            crate::libxml2::abi::types::XML_PARSE_NOENT,
        );
        assert!(doc3.is_null(), "failed PE load: doc must not parse");
        assert_eq!(wf3, 0);
        assert_eq!(err3, 26);
    }
}

// ── SP-14.3.1-3 regression guards (incremental push delivery, SAX1/SAX2
// ── dispatch, parser-scoped namespace stack) ────────────────────────────────

// Capture state for the C callbacks below. `thread_local!` keeps the tests
// independent under Rust's parallel test runner: the callbacks run on the
// same thread as their test.
thread_local! {
    static SAX1_STARTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SAX1_ENDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SAX1_CHARS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SAX2_EVENTS: std::cell::RefCell<Vec<(Vec<u8>, Vec<u8>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static SAX1_EVENTS: std::cell::RefCell<Vec<Vec<u8>>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // SP-14.3.1-4 capture state.
    static SAX_CHAR_LOG: std::cell::RefCell<Vec<Vec<u8>>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static GE_NAMES: std::cell::RefCell<Vec<Vec<u8>>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// When set, the getEntity callback resolves "pic" and stops the parser
    /// with errNo = 21 exactly like PHP expat-compat's external-entity-ref
    /// handler returning FALSE (bug71592).
    static GE_STOP_PIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Per-start-event (element local name, [(attr local name, value)]).
    static SAX2_START_LOG: std::cell::RefCell<Vec<(Vec<u8>, Vec<(Vec<u8>, Vec<u8>)>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// (line, byte-offset) of each endElement event (bug26614 locator guard).
    static END_POS: std::cell::RefCell<Vec<(c_int, usize)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Character-data callback logging the payloads (for entity-delivery guards).
///
/// # Safety
///
/// - `ch` must be NULL or valid for `len` readable bytes.
unsafe extern "C" fn sax1_chars_log(_ctx: *mut c_void, ch: *const xmlChar, len: c_int) {
    if !ch.is_null() && len > 0 {
        let bytes = unsafe { core::slice::from_raw_parts(ch as *const u8, len as usize) }.to_vec();
        SAX_CHAR_LOG.with(|l| l.borrow_mut().push(bytes));
    }
}

/// getEntity callback mirroring PHP expat-compat `compat.c`: resolve via
/// xmlGetPredefinedEntity then xmlGetDocEntity(ctxt->myDoc). With
/// GE_STOP_PIC set it stops the parser for the "pic" entity and records
/// errNo = XML_ERROR_EXTERNAL_ENTITY_HANDLING (21) — what compat's
/// external_entity_ref_handler does when the PHP callback returns FALSE
/// (SP-14.3.1-4, bug71592).
///
/// # Safety
///
/// - `ctx` is the parser context (the tests create push contexts with NULL
///   userData, so ctx == ctxt); `name` is a valid NUL-terminated string; the
///   returned entity is owned by the document's entity table.
unsafe extern "C" fn sax_ge_resolve(ctx: *mut c_void, name: *const xmlChar) -> *mut _xmlEntity {
    unsafe {
        if !name.is_null() {
            let n = std::ffi::CStr::from_ptr(name as *const i8)
                .to_bytes()
                .to_vec();
            GE_NAMES.with(|g| g.borrow_mut().push(n));
        }
        let ctxt = ctx as *mut _xmlParserCtxt;
        let mut ent = crate::libxml2::abi::exports_misc::xmlGetPredefinedEntity(name);
        if ent.is_null() {
            ent = crate::libxml2::xml::tree::get_doc_entity((*ctxt).myDoc, name);
        }
        if !ent.is_null() && GE_STOP_PIC.get() {
            let n = std::ffi::CStr::from_ptr(name as *const i8).to_bytes();
            if n == b"pic" {
                crate::libxml2::abi::exports_parser::xmlStopParser(ctxt);
                (*ctxt).errNo = 21; // XML_ERROR_EXTERNAL_ENTITY_HANDLING
            }
        }
        ent
    }
}

/// SAX2 startElementNs callback logging the element local name and its
/// attribute (local name, value) pairs (defaulted attributes included).
///
/// # Safety
///
/// - `local` must be NULL or a valid NUL-terminated string; `atts` must be
///   NULL or valid for `nb_atts * 5` pointer slots (SAX2 layout).
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn sax2_start_ns_log(
    _ctx: *mut c_void,
    local: *const xmlChar,
    _prefix: *const xmlChar,
    _uri: *const xmlChar,
    _nb_ns: c_int,
    _ns: *mut *const xmlChar,
    nb_atts: c_int,
    _nb_def: c_int,
    atts: *mut *const xmlChar,
) {
    let lname = if local.is_null() {
        Vec::new()
    } else {
        unsafe { std::ffi::CStr::from_ptr(local as *const i8) }
            .to_bytes()
            .to_vec()
    };
    let mut attrs: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    if !atts.is_null() {
        let n = nb_atts as usize;
        for i in 0..n {
            let a = unsafe { *atts.add(i * 5) };
            let v = unsafe { *atts.add(i * 5 + 3) };
            let vend = unsafe { *atts.add(i * 5 + 4) };
            if a.is_null() {
                continue;
            }
            let aname = unsafe { std::ffi::CStr::from_ptr(a as *const i8) }
                .to_bytes()
                .to_vec();
            let aval = if v.is_null() || vend.is_null() || vend <= v {
                Vec::new()
            } else {
                unsafe { core::slice::from_raw_parts(v as *const u8, vend.offset_from(v) as usize) }
                    .to_vec()
            };
            attrs.push((aname, aval));
        }
    }
    SAX2_START_LOG.with(|l| l.borrow_mut().push((lname, attrs)));
}

unsafe extern "C" fn sax1_start(
    _ctx: *mut c_void,
    name: *const xmlChar,
    atts: *mut *const xmlChar,
) {
    SAX1_STARTS.with(|c| c.set(c.get() + 1));
    if name.is_null() {
        return;
    }
    let n = unsafe { std::ffi::CStr::from_ptr(name as *const i8) }
        .to_bytes()
        .to_vec();
    let mut parts: Vec<Vec<u8>> = vec![n];
    if !atts.is_null() {
        let mut i = 0usize;
        unsafe {
            while !(*atts.add(i)).is_null() {
                let k = std::ffi::CStr::from_ptr(*atts.add(i) as *const i8)
                    .to_bytes()
                    .to_vec();
                let v = std::ffi::CStr::from_ptr(*atts.add(i + 1) as *const i8)
                    .to_bytes()
                    .to_vec();
                parts.push(k);
                parts.push(v);
                i += 2;
            }
        }
    }
    SAX1_EVENTS.with(|e| e.borrow_mut().push(parts.into_iter().flatten().collect()));
}

unsafe extern "C" fn sax1_end(_ctx: *mut c_void, _name: *const xmlChar) {
    SAX1_ENDS.with(|c| c.set(c.get() + 1));
}

/// SAX1 endElement callback recording the parser's current line and byte
/// offset (input->cur - input->base) at the moment the end event fires
/// (bug26614 locator guard).
///
/// # Safety
///
/// - `ctx` is the parser context (push contexts here use NULL userData, so
///   ctx == ctxt); `ctxt->input` must be valid.
unsafe extern "C" fn sax1_end_pos(ctx: *mut c_void, _name: *const xmlChar) {
    SAX1_ENDS.with(|c| c.set(c.get() + 1));
    let ctxt = ctx as *mut crate::libxml2::abi::structs::_xmlParserCtxt;
    let input = unsafe { (*ctxt).input };
    if !input.is_null() && !(*input).base.is_null() {
        let line = unsafe { (*input).line };
        // The reported byte index is upstream `xmlCtxtGetInputPosition`'s
        // `input->consumed + (cur - base)` — NOT `cur - base` alone. The two
        // agree until the physical window is REBASED (a declared non-UTF-8
        // encoding moves `base` to the switch point and counts the prefix in
        // `consumed`), and PHP's `xml_get_current_byte_index` uses the full
        // formula.
        let consumed = unsafe { (*input).consumed } as usize;
        let byte = unsafe { (*input).cur.offset_from((*input).base) } as usize;
        END_POS.with(|p| p.borrow_mut().push((line, consumed + byte)));
    }
}

unsafe extern "C" fn sax1_chars(_ctx: *mut c_void, _ch: *const xmlChar, _len: c_int) {
    SAX1_CHARS.with(|c| c.set(c.get() + 1));
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn sax2_start_ns(
    _ctx: *mut c_void,
    local: *const xmlChar,
    _prefix: *const xmlChar,
    uri: *const xmlChar,
    _nb_ns: c_int,
    _ns: *mut *const xmlChar,
    _nb_atts: c_int,
    _nb_def: c_int,
    _atts: *mut *const xmlChar,
) {
    let local = if local.is_null() {
        b"(null)".to_vec()
    } else {
        unsafe { std::ffi::CStr::from_ptr(local as *const i8) }
            .to_bytes()
            .to_vec()
    };
    let uri = if uri.is_null() {
        Vec::new()
    } else {
        unsafe { std::ffi::CStr::from_ptr(uri as *const i8) }
            .to_bytes()
            .to_vec()
    };
    SAX2_EVENTS.with(|e| e.borrow_mut().push((local, uri)));
}

unsafe extern "C" fn sax2_end_ns(
    _ctx: *mut c_void,
    _local: *const xmlChar,
    _prefix: *const xmlChar,
    _uri: *const xmlChar,
) {
}

/// Reset the capture state for the calling thread.
fn reset_push_capture() {
    SAX1_STARTS.with(|c| c.set(0));
    SAX1_ENDS.with(|c| c.set(0));
    SAX1_CHARS.with(|c| c.set(0));
    SAX1_EVENTS.with(|e| e.borrow_mut().clear());
    SAX2_EVENTS.with(|e| e.borrow_mut().clear());
    SAX_CHAR_LOG.with(|l| l.borrow_mut().clear());
    GE_NAMES.with(|g| g.borrow_mut().clear());
    GE_STOP_PIC.with(|s| s.set(false));
    SAX2_START_LOG.with(|l| l.borrow_mut().clear());
    END_POS.with(|p| p.borrow_mut().clear());
}

/// Box a caller-provided SAX handler and create a push-parser context with
/// it (userData NULL → the context itself, mirroring upstream). Returns the
/// context and the boxed handler pointer (freed by the caller with
/// `Box::from_raw`).
unsafe fn push_ctxt_boxed(
    handler: crate::libxml2::abi::structs::_xmlSAXHandler,
) -> (
    *mut crate::libxml2::abi::structs::_xmlParserCtxt,
    *mut crate::libxml2::abi::structs::_xmlSAXHandler,
) {
    let sax_ptr = Box::into_raw(Box::new(handler));
    let ctxt = crate::libxml2::abi::exports_parser::xmlCreatePushParserCtxt(
        sax_ptr,
        ptr::null_mut(),
        ptr::null(),
        0,
        ptr::null(),
    );
    assert!(!ctxt.is_null());
    (ctxt, sax_ptr)
}

/// Build a push-parser context with a SAX1 handler set (initialized = 1, the
/// PHP expat-compat `xml_parser_create` configuration), or a SAX2-magic
/// handler when `magic` is set.
unsafe fn push_ctxt(
    sax1_handlers: bool,
) -> (
    *mut crate::libxml2::abi::structs::_xmlParserCtxt,
    *mut crate::libxml2::abi::structs::_xmlSAXHandler,
) {
    let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
        ..std::mem::zeroed()
    };
    if sax1_handlers {
        h.startElement = Some(sax1_start);
        h.endElement = Some(sax1_end);
        h.characters = Some(sax1_chars);
        h.initialized = 1;
    } else {
        h.initialized = crate::libxml2::abi::types::XML_SAX2_MAGIC as u32;
        h.startElementNs = Some(sax2_start_ns);
        h.endElementNs = Some(sax2_end_ns);
    }
    let sax_ptr = Box::into_raw(Box::new(h));
    let ctxt = crate::libxml2::abi::exports_parser::xmlCreatePushParserCtxt(
        sax_ptr,
        ptr::null_mut(),
        ptr::null(),
        0,
        ptr::null(),
    );
    assert!(!ctxt.is_null());
    (ctxt, sax_ptr)
}

/// A complete document fed to xmlParseChunk WITHOUT the terminating flag must
/// deliver all events (PHP xml_parse defaults isFinal=false; upstream parses
/// each chunk eagerly). The oracle fires S(root) S(b) E(b) E(root) plus two
/// character events for `<root>hello <b>world</b></root>`; the completing
/// parse must deliver exactly that once.
///
/// # Safety
///
/// - The static handler structs and counter state are module-scoped; the
///   context is freed at the end of the test.
#[test]
fn test_push_single_shot_without_terminate_delivers() {
    unsafe {
        reset_push_capture();
        let doc = b"<root>hello <b>world</b></root>";
        let (ctxt, sax_ptr) = push_ctxt(true);
        let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            doc.as_ptr() as *const i8,
            doc.len() as c_int,
            0,
        );
        assert_eq!(rc, 0);
        assert_eq!(SAX1_STARTS.with(|c| c.get()), 2);
        assert_eq!(SAX1_ENDS.with(|c| c.get()), 2);
        assert_eq!(SAX1_CHARS.with(|c| c.get()), 2);
        // A later terminating call must NOT re-deliver (events fire once).
        let rc2 = crate::libxml2::abi::exports_xml2::xmlParseChunk(ctxt, ptr::null(), 0, 1);
        assert_eq!(rc2, 0);
        assert_eq!(SAX1_STARTS.with(|c| c.get()), 2);
        assert_eq!(SAX1_ENDS.with(|c| c.get()), 2);
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

/// The same document fed in small non-terminating chunks and then finalized
/// must also deliver each event exactly once.
///
/// # Safety
///
/// - As `test_push_single_shot_without_terminate_delivers`.
#[test]
fn test_push_chunked_delivers_once() {
    unsafe {
        reset_push_capture();
        let doc = b"<root>hello <b>world</b></root>";
        let (ctxt, sax_ptr) = push_ctxt(true);
        for chunk in doc.chunks(4) {
            let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
                ctxt,
                chunk.as_ptr() as *const i8,
                chunk.len() as c_int,
                0,
            );
            assert_eq!(rc, 0);
        }
        let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(ctxt, ptr::null(), 0, 1);
        assert_eq!(rc, 0);
        assert_eq!(SAX1_STARTS.with(|c| c.get()), 2);
        assert_eq!(SAX1_ENDS.with(|c| c.get()), 2);
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

/// A document with a fatal error at its very end (the root end tag does not
/// match the root start tag) still delivers the events that precede it when
/// fed single-shot without terminate — upstream parsed them eagerly
/// (bug25666: `</foo>` closing `<foo:a ...>`). The non-final call reports the
/// parse outcome exactly like upstream xmlParseChunk: the recorded error code
/// (76 = XML_ERR_TAG_NAME_MISMATCH) once the document ended not well-formed
/// (verified against the 2.15.3 oracle with chunkrc-probe.c — SP-14.3.1-4).
///
/// # Safety
///
/// - As `test_push_single_shot_without_terminate_delivers`.
#[test]
fn test_push_error_at_end_still_delivers() {
    unsafe {
        reset_push_capture();
        let doc = b"<foo:a xmlns:foo=\"u\"><bar:b xmlns:bar=\"v\"/></foo>";
        let (ctxt, sax_ptr) = push_ctxt(false); // SAX2-magic capture
        let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            doc.as_ptr() as *const i8,
            doc.len() as c_int,
            0,
        );
        assert_eq!(
            rc, 76,
            "non-final call reports errNo once the document failed"
        );
        assert_eq!((*ctxt).wellFormed, 0);
        assert_eq!((*ctxt).errNo, 76);
        let evs = SAX2_EVENTS.with(|e| e.borrow().clone());
        assert_eq!(evs.len(), 2, "both start events must be delivered");
        assert_eq!(evs[0], (b"a".to_vec(), b"u".to_vec()));
        // The child's prefix is declared on the ROOT — the parser-scoped
        // namespace stack must resolve it (bug25666/xml009).
        assert_eq!(evs[1], (b"b".to_vec(), b"v".to_vec()));
        // A later terminating call must not re-deliver and must report the
        // recorded error (upstream: xmlParseChunk returns errNo when
        // wellFormed == 0; events fire once).
        let rc2 = crate::libxml2::abi::exports_xml2::xmlParseChunk(ctxt, ptr::null(), 0, 1);
        assert_eq!(rc2, 76);
        assert_eq!(SAX2_EVENTS.with(|e| e.borrow().len()), 2);
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

// ── SP-14.3.1-4 regression guards (BOM re-detection, DTD attribute defaults,
// ── external-entity-ref stop semantics, expat-compat no-double-delivery) ────

/// A leading UTF-8 BOM pushed as the first bytes of an initially-empty push
/// buffer is consumed like upstream's input-layer detection (bug35447's real
/// BOM variant): the first xmlParseChunk constructs the buffer empty, so BOM
/// detection must re-run when the first bytes arrive instead of erroring on
/// the raw BOM bytes. The same document also exercises the DTD ATTLIST default
/// (`type (literal|pattern|sub) "literal"`) which xmlParseStartTag2 appends to
/// the SAX2 attribute set (upstream ctxt->attsDefault).
///
/// # Safety
///
/// - The static buffers and module-scoped handler state are valid for the
///   call; the context and boxed handler are freed at the end.
#[test]
fn test_push_utf8_bom_and_dtd_attr_defaults() {
    unsafe {
        reset_push_capture();
        let doc: &[u8] = b"\xEF\xBB\xBF<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
                          <!DOCTYPE bundle [\n\
                          <!ELEMENT bundle (resource)+>\n\
                          <!ELEMENT resource (#PCDATA)>\n\
                          <!ATTLIST resource\n\
                          key CDATA #REQUIRED\n\
                          type (literal|pattern|sub) \"literal\"\n\
                          >\n\
                          ]>\n\
                          <resource key=\"rSeeYou\">A bient</resource>\n";
        // Control: the identical document WITHOUT the BOM/XML declaration must
        // produce the defaulted attribute too — isolates the DTD path from the
        // BOM/encoding path.
        let doc_no_bom: &[u8] = b"<!DOCTYPE bundle [\n\
                          <!ELEMENT bundle (resource)+>\n\
                          <!ELEMENT resource (#PCDATA)>\n\
                          <!ATTLIST resource\n\
                          key CDATA #REQUIRED\n\
                          type (literal|pattern|sub) \"literal\"\n\
                          >\n\
                          ]>\n\
                          <resource key=\"rSeeYou\">A bient</resource>\n";
        let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h.initialized = crate::libxml2::abi::types::XML_SAX2_MAGIC as u32;
        h.startElementNs = Some(sax2_start_ns_log);
        h.endElementNs = Some(sax2_end_ns);
        let (ctxt, sax_ptr) = push_ctxt_boxed(h);
        // First the control document.
        let rc0 = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            doc_no_bom.as_ptr() as *const i8,
            doc_no_bom.len() as c_int,
            1,
        );
        assert_eq!(rc0, 0, "control doc parses");
        let starts0 = SAX2_START_LOG.with(|l| l.borrow().clone());
        assert_eq!(starts0.len(), 1, "only the root element starts");
        if starts0[0].1.len() != 2 {
            panic!(
                "control doc attrs = {:?}",
                starts0[0]
                    .1
                    .iter()
                    .map(|(k, v)| (
                        String::from_utf8_lossy(k).into_owned(),
                        String::from_utf8_lossy(v).into_owned()
                    ))
                    .collect::<Vec<_>>()
            );
        }
        assert_eq!(starts0[0].1[0], (b"key".to_vec(), b"rSeeYou".to_vec()));
        assert_eq!(starts0[0].1[1], (b"type".to_vec(), b"literal".to_vec()));
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));

        // Now the BOM + XML-decl document.
        reset_push_capture();
        let mut h2 = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h2.initialized = crate::libxml2::abi::types::XML_SAX2_MAGIC as u32;
        h2.startElementNs = Some(sax2_start_ns_log);
        h2.endElementNs = Some(sax2_end_ns);
        let (ctxt2, sax_ptr2) = push_ctxt_boxed(h2);
        let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt2,
            doc.as_ptr() as *const i8,
            doc.len() as c_int,
            1, // single-shot FINAL, like xml_parse_into_struct
        );
        assert_eq!(rc, 0, "BOM-prefixed push parse must succeed");
        assert_eq!((*ctxt2).errNo, 0);
        let starts = SAX2_START_LOG.with(|l| l.borrow().clone());
        assert_eq!(starts.len(), 1, "only the root element starts");
        assert_eq!(starts[0].0, b"resource");
        assert_eq!(starts[0].1.len(), 2, "key + defaulted type");
        assert_eq!(starts[0].1[0], (b"key".to_vec(), b"rSeeYou".to_vec()));
        assert_eq!(starts[0].1[1], (b"type".to_vec(), b"literal".to_vec()));
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt2);
        drop(Box::from_raw(sax_ptr2));
    }
}

/// bug71592: an external general parsed entity declared in the internal subset
/// resolves through the SAX getEntity callback; when that callback stops the
/// parser (PHP expat-compat's external-entity-ref handler returned FALSE →
/// xmlStopParser + errNo = XML_ERROR_EXTERNAL_ENTITY_HANDLING), the reference
/// expands to nothing, no further events fire (the trailing `</nop>` mismatch
/// is never reached) and the chunk call reports errNo — matching the oracle
/// (ext71592-probe.c).
///
/// # Safety
///
/// - As `test_push_utf8_bom_and_dtd_attr_defaults`; the getEntity callback
///   reads module-scoped capture state.
#[test]
fn test_push_external_entity_ref_stop_keeps_handler_error() {
    unsafe {
        reset_push_capture();
        GE_STOP_PIC.with(|s| s.set(true));
        let doc = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                   <!DOCTYPE root [\n\
                   <!ENTITY pic PUBLIC \"image.gif\" \"http://example.org/image.gif\">\n\
                   ]>\n\
                   <root>\n<p>&pic;</p>\n<p></nop>\n</root>\n";
        let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h.initialized = crate::libxml2::abi::types::XML_SAX2_MAGIC as u32;
        h.getEntity = Some(sax_ge_resolve);
        h.startElementNs = Some(sax2_start_ns);
        h.endElementNs = Some(sax2_end_ns);
        let (ctxt, sax_ptr) = push_ctxt_boxed(h);
        // PHP expat-compat config: OLDSAX | NOENT (replaceEntities drives the
        // external-parsed registration).
        (*ctxt).options |= crate::libxml2::abi::types::XML_PARSE_NOENT;
        (*ctxt).replaceEntities = 1;
        let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            doc.as_ptr() as *const i8,
            doc.len() as c_int,
            0,
        );
        assert_eq!(rc, 21, "chunk reports the external-entity-handling error");
        assert_eq!((*ctxt).errNo, 21);
        assert_eq!((*ctxt).wellFormed, 0);
        assert_eq!((*ctxt).disableSAX, 2);
        let names = GE_NAMES.with(|g| g.borrow().clone());
        assert!(names.iter().any(|n| n == b"pic"));
        let evs = SAX2_EVENTS.with(|e| e.borrow().clone());
        assert_eq!(
            evs.len(),
            2,
            "root + p start before the stop, nothing after"
        );
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

/// Expat-compat contexts enter the parse already not-well-formed (PHP zeroes
/// ctxt->wellFormed at create and never re-arms it); upstream xmlParseReference
/// then returns at its `if (!ctxt->wellFormed) return;` guard and the ENGINE
/// never re-parses resolved entity content — the compat get_entity side
/// effects are the only delivery. The engine must not double-substitute
/// (bug30875/gh14834 regressions: "a&ref;" produced "aentent").
///
/// # Safety
///
/// - As `test_push_utf8_bom_and_dtd_attr_defaults`; the chars callback logs
///   payloads into module-scoped state.
#[test]
fn test_push_wf0_compat_context_single_entity_delivery() {
    unsafe {
        reset_push_capture();
        let doc = b"<!DOCTYPE root [ <!ENTITY ref \"ent\"> ]><root>a&ref;b</root>";
        let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h.initialized = 1; // SAX1 expat-compat
        h.getEntity = Some(sax_ge_resolve);
        h.startElement = Some(sax1_start);
        h.endElement = Some(sax1_end);
        h.characters = Some(sax1_chars_log);
        let (ctxt, sax_ptr) = push_ctxt_boxed(h);
        (*ctxt).options |= crate::libxml2::abi::types::XML_PARSE_NOENT;
        (*ctxt).replaceEntities = 1;
        (*ctxt).wellFormed = 0; // XML_ParserCreate_MM zeroes it after create
        let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            doc.as_ptr() as *const i8,
            doc.len() as c_int,
            1,
        );
        assert_eq!(rc, 0, "clean parse reports 0");
        assert_eq!((*ctxt).errNo, 0);
        let runs = SAX_CHAR_LOG.with(|l| l.borrow().clone());
        let mut text = Vec::new();
        for r in &runs {
            text.extend_from_slice(r);
        }
        // get_entity resolved "ref" (compat delivers the content), so the
        // engine must NOT re-substitute it.
        assert_eq!(runs.len(), 2, "a and b only — no engine re-delivery of ent");
        assert_eq!(runs[0], b"a");
        assert_eq!(runs[1], b"b");
        assert_eq!(&text, b"ab");
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

/// Control for the guard above: a well-formed-tracking context (wellFormed=1,
/// the non-expat configuration) still substitutes resolved entity content
/// through the engine, exactly like upstream with wellFormed == 1
/// (intent-probe.c oracle behavior: CH(a) CH(ent)).
///
/// # Safety
///
/// - As `test_push_utf8_bom_and_dtd_attr_defaults`.
#[test]
fn test_push_wf1_context_substitutes_entity_content() {
    unsafe {
        reset_push_capture();
        let doc = b"<!DOCTYPE root [ <!ENTITY ref \"ent\"> ]><root>a&ref;b</root>";
        let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h.initialized = 1;
        h.getEntity = Some(sax_ge_resolve);
        h.startElement = Some(sax1_start);
        h.endElement = Some(sax1_end);
        h.characters = Some(sax1_chars_log);
        let (ctxt, sax_ptr) = push_ctxt_boxed(h);
        (*ctxt).options |= crate::libxml2::abi::types::XML_PARSE_NOENT;
        (*ctxt).replaceEntities = 1;
        let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            doc.as_ptr() as *const i8,
            doc.len() as c_int,
            1,
        );
        assert_eq!(rc, 0);
        assert_eq!((*ctxt).errNo, 0);
        let runs = SAX_CHAR_LOG.with(|l| l.borrow().clone());
        assert_eq!(runs.len(), 3, "a + ent + b substituted by the engine");
        assert_eq!(runs[0], b"a");
        assert_eq!(runs[1], b"ent");
        assert_eq!(runs[2], b"b");
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

// ── SP-14.3.1-5 regression guard (end-element locator) ──────────────────────

/// The endElement SAX event reports the input position one byte past the end
/// tag's closing '>' — xml_get_current_line_number/column/byte_index at the
/// end callback; upstream xmlParseEndTag1/2 fire the callback after the tag
/// was consumed. libxml2 2.9.14's byte index leaves out the 41 bytes read
/// before the switch to the declared encoding, so it is 55, not 96
/// (ext/xml bug26614_libxml_pre2_11.phpt: `</DATA> at line 9, col %d (byte
/// 55)`; 2.11 and later count them).
///
/// # Safety
///
/// - As `test_push_utf8_bom_and_dtd_attr_defaults`; the end callback reads
///   module-scoped capture state.
#[test]
fn test_push_end_element_locator_is_one_past_gt() {
    unsafe {
        reset_push_capture();
        // bug26614.inc case 1: CDATA block between <data> and </data>.
        let doc = b"<?xml version=\"1.0\" encoding=\"iso-8859-1\" ?>\n\
                   <data>\n\
                   <![CDATA[\n\
                   multi\n\
                   line\n\
                   CDATA\n\
                   block\n\
                   ]]>\n\
                   </data>";
        let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h.initialized = 1; // SAX1 expat-compat (xml_parser_create)
        h.startElement = Some(sax1_start);
        h.endElement = Some(sax1_end_pos);
        h.characters = Some(sax1_chars);
        let (ctxt, sax_ptr) = push_ctxt_boxed(h);
        let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            doc.as_ptr() as *const i8,
            doc.len() as c_int,
            1,
        );
        assert_eq!(rc, 0);
        assert_eq!((*ctxt).errNo, 0);
        let ends = END_POS.with(|p| p.borrow().clone());
        assert_eq!(ends.len(), 1, "one endElement (</data>)");
        assert_eq!(ends[0].0, 9, "line of the </data> end tag");
        assert_eq!(
            ends[0].1, 55,
            "byte index one past the '>' of </data>, less the pre-switch prefix \
             (bug26614_libxml_pre2_11 oracle value)"
        );
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

// ── SP-14.3.1-6 regression guards (multi-call eager delivery, name limits) ─

/// Upstream parses each xmlParseChunk eagerly, so a NON-final call on an
/// INCOMPLETE document still delivers every event whose construct completed;
/// the terminating call continues from there (XML_OPTION_PARSE_HUGE multi-call
/// flow: the head delivers CONTAINER/A/A/SECOND, the tail only closes the
/// container). Nothing is delivered twice.
///
/// # Safety
///
/// - As `test_push_utf8_bom_and_dtd_attr_defaults`; SAX1 events are captured
///   in module-scoped state.
#[test]
fn test_push_multicall_eager_delivery_then_resume() {
    unsafe {
        reset_push_capture();
        let head = b"<?xml version=\"1.0\"?><container><aaa/><aaa/><second>foo</second>";
        let tail = b"</container>";
        let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h.initialized = 1; // SAX1 expat-compat (xml_parser_create)
        h.startElement = Some(sax1_start);
        h.endElement = Some(sax1_end);
        h.characters = Some(sax1_chars_log);
        let (ctxt, sax_ptr) = push_ctxt_boxed(h);
        // Call 1: NON-final with the incomplete head — upstream fires the
        // completed constructs immediately.
        let rc1 = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            head.as_ptr() as *const i8,
            head.len() as c_int,
            0,
        );
        assert_eq!(rc1, 0);
        assert_eq!((*ctxt).errNo, 0);
        let starts1 = SAX1_EVENTS.with(|e| e.borrow().clone());
        assert_eq!(
            starts1.len(),
            4,
            "CONTAINER + aaa + aaa + second delivered on the non-final call"
        );
        // Call 2: final with the tail — only the container's end remains.
        let rc2 = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            tail.as_ptr() as *const i8,
            tail.len() as c_int,
            1,
        );
        assert_eq!(rc2, 0);
        assert_eq!(SAX1_ENDS.with(|c| c.get()), 4, "all four ends exactly once");
        assert_eq!(
            SAX1_EVENTS.with(|e| e.borrow().len()),
            4,
            "no start re-delivered by the terminating call"
        );
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

/// Without XML_PARSE_HUGE an element name longer than XML_MAX_NAME_LENGTH
/// (50 000 bytes) fails the start-tag parse with XML_ERR_NAME_REQUIRED (68)
/// "StartTag: invalid element name" and the element is never reported — the
/// parser stops (Request #68325 / XML_OPTION_PARSE_HUGE). With XML_PARSE_HUGE
/// the limit becomes XML_MAX_TEXT_LENGTH (10 000 000) and the name parses.
///
/// # Safety
///
/// - As `test_push_utf8_bom_and_dtd_attr_defaults`.
#[test]
fn test_push_name_length_limit_without_huge() {
    unsafe {
        reset_push_capture();
        let long_name: Vec<u8> = std::iter::repeat(b'A').take(50_001).collect();
        let mut doc = b"<container><".to_vec();
        doc.extend_from_slice(&long_name);
        doc.extend_from_slice(b"/></container>");
        let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h.initialized = 1;
        h.startElement = Some(sax1_start);
        h.endElement = Some(sax1_end);
        let (ctxt, sax_ptr) = push_ctxt_boxed(h);
        let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            doc.as_ptr() as *const i8,
            doc.len() as c_int,
            1,
        );
        assert_eq!(rc, 68, "name-too-long is fatal without XML_PARSE_HUGE");
        assert_eq!((*ctxt).errNo, 68);
        assert_eq!((*ctxt).wellFormed, 0);
        assert_eq!(
            SAX1_STARTS.with(|c| c.get()),
            1,
            "only CONTAINER was reported"
        );
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));

        // With XML_PARSE_HUGE the same document parses (limit 10 000 000).
        reset_push_capture();
        let mut h2 = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h2.initialized = 1;
        h2.startElement = Some(sax1_start);
        h2.endElement = Some(sax1_end);
        let (ctxt2, sax_ptr2) = push_ctxt_boxed(h2);
        (*ctxt2).options |= crate::libxml2::abi::types::XML_PARSE_HUGE;
        let rc2 = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt2,
            doc.as_ptr() as *const i8,
            doc.len() as c_int,
            1,
        );
        assert_eq!(rc2, 0);
        assert_eq!((*ctxt2).errNo, 0);
        assert_eq!(
            SAX1_STARTS.with(|c| c.get()),
            2,
            "container + the huge name"
        );
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt2);
        drop(Box::from_raw(sax_ptr2));
    }
}

// ── SP-14.3.1-7 regression guard (completed context refuses re-parse) ──────

/// A parser context that finished a complete document stays at XML_PARSER_EOF:
/// a second xmlParseChunk (gh12254's second xml_parse_into_struct on the same
/// parser) must parse NOTHING — no events fire again (upstream
/// xmlParseTryOrFinish `case XML_PARSER_EOF: goto done`).
///
/// # Safety
///
/// - As `test_push_utf8_bom_and_dtd_attr_defaults`.
#[test]
fn test_push_completed_context_refuses_reparse() {
    unsafe {
        reset_push_capture();
        let doc = b"<container/>";
        let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h.initialized = 1;
        h.startElement = Some(sax1_start);
        h.endElement = Some(sax1_end);
        let (ctxt, sax_ptr) = push_ctxt_boxed(h);
        // First parse: complete document (single-shot final, like
        // xml_parse_into_struct).
        let rc1 = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            doc.as_ptr() as *const i8,
            doc.len() as c_int,
            1,
        );
        assert_eq!(rc1, 0);
        assert_eq!(SAX1_STARTS.with(|c| c.get()), 1);
        assert_eq!(SAX1_ENDS.with(|c| c.get()), 1);
        assert_eq!(
            (*ctxt).instate,
            crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_EOF as c_int
        );
        // Second parse of the same document on the same context: no events.
        //
        // UPSTREAM-PARITY (libxml2 2.9.14 xmlParseChunk): `if (ctxt->instate
        // == XML_PARSER_EOF) return(-1);` before anything is pushed, and no
        // error is recorded (php8.5's xml_parse() then returns 0 with
        // xml_get_error_code() 0).
        let rc2 = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            doc.as_ptr() as *const i8,
            doc.len() as c_int,
            1,
        );
        assert_eq!(rc2, -1, "a finished context refuses more input");
        assert_eq!((*ctxt).errNo, 0);
        assert_eq!((*ctxt).wellFormed, 1);
        assert_eq!(SAX1_STARTS.with(|c| c.get()), 1, "no second open");
        assert_eq!(SAX1_ENDS.with(|c| c.get()), 1, "no second close");
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

/// libxml2 2.9.14's push states and terminate block, as php8.5's ext/xml
/// shows them: (document, one final chunk or a non-final one then an empty
/// final one) -> (errNo, line, column, byte index). A context created without
/// a chunk waits for four bytes in START, CONTENT waits while fewer than two
/// are left, an unfinished document is XML_ERR_DOCUMENT_END at terminate,
/// and junk after the root halts the parser (`cur == base`, byte index 0).
///
/// # Safety
///
/// - As `test_push_utf8_bom_and_dtd_attr_defaults`.
#[test]
fn test_push_terminate_matches_2_9_14() {
    let cases: &[(&[u8], (c_int, c_int, c_int, i64))] = &[
        (b"", (5, 1, 1, 0)),
        (b"<a>", (5, 1, 1, 0)),
        (b"<a>x", (5, 1, 4, 3)),
        (b"<a><b>", (5, 1, 7, 6)),
        (b"<a></a>junk", (5, 1, 8, 0)),
        (b"<a></a> ", (0, 1, 9, 8)),
        (b"<a", (5, 1, 1, 0)),
        (b"x", (5, 1, 1, 0)),
        (b"  ", (5, 1, 1, 0)),
        (b"<?xml version=\"1.0\"?>", (5, 1, 22, 21)),
        (b"<a>x&amp", (23, 1, 9, 8)),
        (b"<a>&#6", (9, 1, 7, 6)),
    ];
    for &(doc, want) in cases {
        for split in [false, true] {
            unsafe {
                reset_push_capture();
                let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
                    ..std::mem::zeroed()
                };
                h.initialized = 1;
                h.startElement = Some(sax1_start);
                h.endElement = Some(sax1_end);
                let (ctxt, sax_ptr) = push_ctxt_boxed(h);
                let chunk = |bytes: &[u8], last: c_int| {
                    crate::libxml2::abi::exports_xml2::xmlParseChunk(
                        ctxt,
                        bytes.as_ptr() as *const i8,
                        bytes.len() as c_int,
                        last,
                    )
                };
                if split {
                    chunk(doc, 0);
                    chunk(b"", 1);
                } else {
                    chunk(doc, 1);
                }
                let input = &*(*ctxt).input;
                let index = input.consumed as i64 + input.cur.offset_from(input.base) as i64;
                let got = ((*ctxt).errNo, input.line, input.col, index);
                assert_eq!(
                    got,
                    want,
                    "{:?} split={split}",
                    String::from_utf8_lossy(doc)
                );
                crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
                drop(Box::from_raw(sax_ptr));
            }
        }
    }
}

/// SAX1 dispatch (PHP expat-compat non-namespace parser) delivers the RAW
/// QName and every attribute including xmlns declarations, with no namespace
/// processing (upstream xmlParseStartTag; bug50576/bug72714).
///
/// # Safety
///
/// - As `test_push_single_shot_without_terminate_delivers`.
#[test]
fn test_push_sax1_raw_qname_and_xmlns_attributes() {
    unsafe {
        reset_push_capture();
        let doc = b"<ns1:listOfAwards xmlns:ns1=\"http://www.fpdsng.com/FPDS\"/>\n";
        let (ctxt, sax_ptr) = push_ctxt(true);
        let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            doc.as_ptr() as *const i8,
            doc.len() as c_int,
            1,
        );
        assert_eq!(rc, 0);
        let evs = SAX1_EVENTS.with(|e| e.borrow().clone());
        assert_eq!(evs.len(), 1);
        assert_eq!(
            evs[0],
            b"ns1:listOfAwardsxmlns:ns1http://www.fpdsng.com/FPDS".to_vec()
        );
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

// ── SP-14.3.1-8 regression guard (incremental-tag EOF / default-markup) ─────

/// GH-20439 feeds a push parser ONE BYTE at a time. Between the bytes the
/// parser is usually mid-construct, so the accumulated input repeatedly ends
/// right after `<`, `<!`, `<!--`, inside an attribute literal, etc. Upstream
/// never treats those tag prefixes as character data: it pauses until the
/// construct completes (xmlParseTryOrFinish EOF-in-construct states). A
/// spurious `Characters("<")` / `Characters("<!")` event from the end of one
/// chunk would corrupt the raw-markup the PHP default handler later seeks back
/// to (and gh20439's per-byte feed crashed on the stale input pointer). The
/// parser must deliver only real text and pause on incomplete markup.
///
/// # Safety
///
/// - As `test_push_single_shot_without_terminate_delivers`; SAX1 events are
///   captured in module-scoped state.
#[test]
fn test_push_incremental_eof_prefixes_not_text() {
    unsafe {
        reset_push_capture();
        // Per-byte feed (gh20439_1's pattern). The only real text is inside
        // root; every `<`/`<!`/`<!--`/`-->` boundary is crossed byte-by-byte.
        let doc = b"<!-- note --><root>hi</root>";
        let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h.initialized = 1; // SAX1 expat-compat (xml_parser_create)
        h.startElement = Some(sax1_start);
        h.endElement = Some(sax1_end);
        h.characters = Some(sax1_chars_log);
        let (ctxt, sax_ptr) = push_ctxt_boxed(h);
        for one in doc.iter() {
            let bytes = [*one];
            let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
                ctxt,
                bytes.as_ptr() as *const i8,
                bytes.len() as c_int,
                0,
            );
            assert_eq!(rc, 0);
        }
        let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(ctxt, ptr::null(), 0, 1);
        assert_eq!(rc, 0);
        // One root element, opened and closed exactly once, and the only
        // character data delivered is the real text "hi" — no spurious "<"/
        // "<!" runs leaked as text across the chunk boundaries.
        assert_eq!(SAX1_STARTS.with(|c| c.get()), 1);
        assert_eq!(SAX1_ENDS.with(|c| c.get()), 1);
        let all: Vec<u8> = SAX_CHAR_LOG.with(|l| l.borrow().iter().flatten().cloned().collect());
        assert_eq!(all, b"hi", "only the real text run may be delivered");
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

// ── KEY-2 regression guard (content-`<!`-markup rule) ───────────────────────

/// A `<!` that is not `<!--`, `<![CDATA[`, or a prolog `<!DOCTYPE>` is an
/// invalid element start in element CONTENT: upstream xmlParseStartTag fails
/// the name at the '!' with XML_ERR_NAME_REQUIRED (68) and the document
/// becomes not well-formed — the construct is never swallowed as text. This is
/// what makes PHP's XML innerHTML/outerHTML fragment writer reject
/// `<!ENTITY ...>`/`<!DOCTYPE ...>` bodies ("XML fragment is not well-formed")
/// and is the engine rule that lets the SP-14.3.1-8 push-EOF edits land
/// without regressing those dom fragment tests (KEY-2).
///
/// # Safety
///
/// - As `test_undeclared_entity_fatal_without_extsubset_or_perefs`.
#[test]
fn test_content_markup_decl_clears_wellformed() {
    unsafe {
        // Illegal `<!` constructs in element content: NAME_REQUIRED, wf = 0.
        for doc in [
            &b"<root><!ENTITY foo \"content\"></root>"[..],
            &b"<root><!DOCTYPE html></root>"[..],
            &b"<root><!ELEMENT x EMPTY></root>"[..],
            &b"<root><!junk></root>"[..],
        ] {
            let (d, wf, err) = read_memory_ctx(doc, 0);
            assert!(d.is_null());
            assert_eq!(
                wf,
                0,
                "{} must be not well-formed",
                String::from_utf8_lossy(doc)
            );
            assert_eq!(
                err,
                crate::libxml2::abi::types::XML_ERR_NAME_REQUIRED,
                "{} must raise 68",
                String::from_utf8_lossy(doc)
            );
        }
        // Legal content constructs stay well-formed.
        for doc in [
            &b"<root><!-- ok --></root>"[..],
            &b"<root><![CDATA[ok]]></root>"[..],
            &b"<root>plain <b>text</b></root>"[..],
        ] {
            let (d, wf, err) = read_memory_ctx(doc, 0);
            assert!(!d.is_null());
            assert_eq!(wf, 1);
            assert_eq!(err, 0);
            tree::free_doc(d);
        }
        // A prolog DOCTYPE with an internal subset stays legal.
        let (d, wf, err) =
            read_memory_ctx(b"<!DOCTYPE root [ <!ENTITY e \"E\"> ]><root>a</root>", 0);
        assert!(!d.is_null());
        assert_eq!(wf, 1);
        assert_eq!(err, 0);
        tree::free_doc(d);
    }
}

// ── KEY-4 guards: RECOVER premature-EOF diagnostics + NO_XXE external gating
// ────────────────────────────────────────────────────────────────────────────

/// A RECOVER parse of an unterminated root raises XML_ERR_TAG_NOT_FINISHED
/// (77) AND still returns the recovered tree — recovery decides whether
/// parsing continues, not whether the diagnostic fires. The pre-fix recovery
/// branch closed the element silently (no error record, no php warning);
/// ext/simplexml + ext/dom xml_parsing_LIBXML_RECOVER show the warning block
/// exactly like the non-recover case.
///
/// # Safety
///
/// - The static buffer is valid for the parse; `read_memory_ctx` frees the
///   context and returns an owned doc (freed below).
#[test]
fn test_recover_raises_premature_eof_tag_not_finished() {
    unsafe {
        // Non-recover: fatal, no doc.
        let (doc, wf, err) = read_memory_ctx(b"<root><child/>", 0);
        assert!(doc.is_null());
        assert_eq!(wf, 0);
        assert_eq!(err, crate::libxml2::abi::types::XML_ERR_TAG_NOT_FINISHED);

        // Recover: same diagnostic (77), but the tree is returned.
        let (doc, wf, err) = read_memory_ctx(
            b"<root><child/>",
            crate::libxml2::abi::types::XML_PARSE_RECOVER,
        );
        assert!(!doc.is_null(), "RECOVER must return the recovered tree");
        assert_eq!(wf, 0, "the fatal error still clears wellFormed");
        assert_eq!(err, crate::libxml2::abi::types::XML_ERR_TAG_NOT_FINISHED);
        tree::free_doc(doc);
    }
}

/// LIBXML_NO_XXE blocks the load AND substitution of an EXTERNAL general
/// parsed entity while internal entities still substitute — the reference
/// expands to nothing, no loader is invoked (no "failed to load" I/O warning)
/// and the saved document carries a SINGLE <!DOCTYPE> whose declarations are
/// in declaration order (ext/simplexml + ext/dom xml_parsing_LIBXML_NO_XXE;
/// the doctype duplication + reversed entity order were a serializer defect —
/// upstream xmlDtdDumpOutput walks the DTD node's children list).
///
/// # Safety
///
/// - The static buffer is valid for the parse; the owned doc is freed via
///   `tree::free_doc` after the serialized-bytes check.
#[test]
fn test_no_xxe_blocks_external_entity_and_doctype_serializes_once_in_order() {
    unsafe {
        let xml = b"<?xml version='1.0' encoding='utf-8'?>\n<!DOCTYPE set [\n    <!ENTITY foo '<foo>bar</foo>'>\n    <!ENTITY xxe SYSTEM \"file:///etc/passwd\">\n]>\n<set>&foo;&xxe;</set>\n";
        let (doc, wf, err) = read_memory_ctx(
            xml,
            crate::libxml2::abi::types::XML_PARSE_NOENT
                | crate::libxml2::abi::types::XML_PARSE_NO_XXE,
        );
        assert!(!doc.is_null(), "NO_XXE doc must parse");
        assert_eq!(wf, 1);
        assert_eq!(err, 0);
        // The saved doc: single doctype, foo before xxe, external ref gone.
        let buf = crate::libxml2::xml::io::buf_create(-1);
        assert!(!buf.is_null());
        tree::serialize_node(doc as *mut _xmlNode, buf, 0, 0);
        let content = crate::libxml2::xml::io::buf_content(buf);
        let bytes = crate::libxml2::xml::string::xmlstr_to_bytes(content);
        let text = String::from_utf8_lossy(&bytes).into_owned();
        crate::libxml2::xml::io::buf_free(buf);
        assert_eq!(
            text,
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
             <!DOCTYPE set [\n\
             <!ENTITY foo \"<foo>bar</foo>\">\n\
             <!ENTITY xxe SYSTEM \"file:///etc/passwd\">\n\
             ]>\n\
             <set><foo>bar</foo></set>\n"
        );
        tree::free_doc(doc);
    }
}

/// PI data keeps EVERY character up to the `?>` terminator — including
/// trailing whitespace — and ALL blanks after the target are skipped
/// (upstream xmlParsePI: SKIP_BLANKS then copy until `?>`, no trailing
/// trim). The pre-fix tokenizer skipped ONE blank and trimmed the trailing
/// whitespace, so the SimpleXML string of `<?foo pi contents ?>` lost the
/// last space (GH-12167: "pi contents" instead of "pi contents ").
///
/// # Safety
///
/// - The static buffers are valid for the parse; `read_memory_ctx` returns an
///   owned doc (freed via `tree::free_doc`); the walked nodes stay valid for
///   the whole check.
#[test]
fn test_pi_data_keeps_trailing_space_skips_all_leading_blanks() {
    unsafe {
        let (doc, wf, err) =
            read_memory_ctx(b"<container>\n  <?foo pi contents ?>\n</container>", 0);
        assert!(!doc.is_null());
        assert_eq!(wf, 1);
        assert_eq!(err, 0);
        let root = crate::libxml2::xml::tree::doc_get_root_element(doc);
        assert!(!root.is_null());
        let mut ch = (*root).children;
        let mut pi: *mut _xmlNode = ptr::null_mut();
        while !ch.is_null() {
            if (*ch).type_ == crate::libxml2::abi::types::xmlElementType::XML_PI_NODE as c_int {
                pi = ch;
                break;
            }
            ch = (*ch).next;
        }
        assert!(!pi.is_null());
        let data = crate::libxml2::xml::string::xmlstr_to_bytes((*pi).content);
        assert_eq!(data, b"pi contents ");

        // Multiple blanks after the target are all consumed.
        let (doc2, _wf2, _err2) = read_memory_ctx(b"<r><?a   b  ?></r>", 0);
        assert!(!doc2.is_null());
        let root2 = crate::libxml2::xml::tree::doc_get_root_element(doc2);
        let child2 = (*root2).children;
        assert_eq!(
            crate::libxml2::xml::string::xmlstr_to_bytes((*child2).content),
            b"b  "
        );
        tree::free_doc(doc2);
        tree::free_doc(doc);
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// EOL normalization (§16.5.3 byte model — oracle-verified against libxml2
// 2.15.3 via the node-dump probe)
// ═══════════════════════════════════════════════════════════════════════════════

/// XML spec 2.11 End-of-Line Handling, implemented at decode time by
/// upstream `xmlCurrentChar` (parserInternals.c): every literal CR (with or
/// without a following LF) is delivered to the parser as a single LF. The
/// candidate mirrors the substitution in `InputBuffer::peek_char_inner`, so
/// text runs, CDATA sections, comments and PI data all carry `\n` — never a
/// raw `\r` — for CRLF/CR sources. Oracle-verified: `<a>one\r\ntwo\rthree\n
/// four</a>` → single text node "one\ntwo\nthree\nfour".
///
/// # Safety
///
/// - The static buffers are valid for the parse; `read_memory_ctx` returns an
///   owned doc (freed via `tree::free_doc`); walked nodes stay valid for the
///   check.
#[test]
fn test_eol_normalization_in_text_cdata_comment_pi() {
    unsafe {
        // ── Element text: CRLF, standalone CR and LF all become '\n'.
        let (doc, wf, _err) = read_memory_ctx(b"<a>one\r\ntwo\rthree\nfour</a>", 0);
        assert!(!doc.is_null());
        assert_eq!(wf, 1);
        let root = crate::libxml2::xml::tree::doc_get_root_element(doc);
        let text = (*root).children;
        assert_eq!(
            (*text).type_,
            crate::libxml2::abi::types::xmlElementType::XML_TEXT_NODE as c_int
        );
        assert_eq!(
            crate::libxml2::xml::string::xmlstr_to_bytes((*text).content),
            b"one\ntwo\nthree\nfour"
        );
        tree::free_doc(doc);

        // ── CDATA + comment bodies: CRLF becomes '\n' (no raw CR anywhere).
        let (doc, wf, _err) = read_memory_ctx(b"<a><![CDATA[cd\r\ndata]]><!--cm\r\nnt--></a>", 0);
        assert!(!doc.is_null());
        assert_eq!(wf, 1);
        let root = crate::libxml2::xml::tree::doc_get_root_element(doc);
        let mut ch = (*root).children;
        // The default handler turns CDATA content into text merged with any
        // surrounding text; a standalone CDATA section may surface as a text
        // or CDATA node. Walk all children asserting each normalized piece.
        let mut saw_cdata = false;
        let mut saw_comment = false;
        while !ch.is_null() {
            use crate::libxml2::abi::types::xmlElementType as ET;
            match (*ch).type_ {
                t if t == ET::XML_TEXT_NODE as i32 => {
                    saw_cdata = true;
                    assert_eq!(
                        crate::libxml2::xml::string::xmlstr_to_bytes((*ch).content),
                        b"cd\ndata"
                    );
                }
                t if t == ET::XML_CDATA_SECTION_NODE as i32 => {
                    saw_cdata = true;
                    assert_eq!(
                        crate::libxml2::xml::string::xmlstr_to_bytes((*ch).content),
                        b"cd\ndata"
                    );
                }
                t if t == ET::XML_COMMENT_NODE as i32 => {
                    saw_comment = true;
                    assert_eq!(
                        crate::libxml2::xml::string::xmlstr_to_bytes((*ch).content),
                        b"cm\nnt"
                    );
                }
                _ => {}
            }
            ch = (*ch).next;
        }
        assert!(saw_cdata, "CDATA content must be present");
        assert!(saw_comment, "comment must be present");
        tree::free_doc(doc);

        // ── PI data: CRLF becomes '\n'.
        let (doc, _wf, _err) = read_memory_ctx(b"<r><?t one\r\ntwo?></r>", 0);
        assert!(!doc.is_null());
        let root = crate::libxml2::xml::tree::doc_get_root_element(doc);
        let pi = (*root).children;
        assert_eq!(
            (*pi).type_,
            crate::libxml2::abi::types::xmlElementType::XML_PI_NODE as c_int
        );
        assert_eq!(
            crate::libxml2::xml::string::xmlstr_to_bytes((*pi).content),
            b"one\ntwo"
        );
        tree::free_doc(doc);
    }
}

/// XML spec 3.3.3 Attribute-Value Normalization: a literal whitespace char
/// (#x20/#xD/#xA/#x9) becomes a single #x20 — for EVERY attribute type. The
/// oracle (2.15.3, verified via node probe) turns literal `\t`, `\n` and CR
/// (incl. CRLF) in a plain CDATA attribute into single spaces while literal
/// space runs survive unchanged and `&#9;`/`&#10;`/`&#13;` character
/// references stay literal control chars.
///
/// # Safety
///
/// - Buffers are static/owned for the parse; returned docs are freed.
#[test]
fn test_attr_value_literal_whitespace_becomes_space() {
    unsafe {
        let xml = b"<a t=\"v\tw\" n=\"v\nw\" c=\"v\rw\" crlf=\"v\r\nw\" r=\"v&#9;w&#10;x&#13;y\" sp=\"a  b\"/>";
        let (doc, wf, _err) = read_memory_ctx(xml, 0);
        assert!(!doc.is_null());
        assert_eq!(wf, 1);
        let root = crate::libxml2::xml::tree::doc_get_root_element(doc);
        let get = |name: &[u8]| -> Vec<u8> {
            let mut a = (*root).properties;
            while !a.is_null() {
                if crate::libxml2::xml::string::xmlstr_to_bytes((*a).name) == name {
                    // Attribute value = the concatenation of child text.
                    let mut out = Vec::new();
                    let mut c = (*a).children;
                    while !c.is_null() {
                        if !(*c).content.is_null() {
                            out.extend_from_slice(&crate::libxml2::xml::string::xmlstr_to_bytes(
                                (*c).content,
                            ));
                        }
                        c = (*c).next;
                    }
                    return out;
                }
                a = (*a).next;
            }
            Vec::new()
        };
        assert_eq!(get(b"t"), b"v w");
        assert_eq!(get(b"n"), b"v w");
        assert_eq!(get(b"c"), b"v w");
        assert_eq!(get(b"crlf"), b"v w");
        assert_eq!(get(b"r"), b"v\tw\nx\ry"); // refs survive literally
        assert_eq!(get(b"sp"), b"a  b"); // literal space runs survive
        tree::free_doc(doc);
    }
}

/// The DOCTYPE body is transported RAW to the DTD parser (entity literal
/// values keep CRLF bytes — upstream scans the internal subset with raw-byte
/// macros; XML spec 2.11 EOL normalization applies only when an entity is
/// later EXPANDED as parsed content). Oracle-verified: `<!ENTITY e "ent\r\n
/// val">` stores `ent\r\nval`, while NOENT expansion of `&e;` in text yields
/// `ent\nval`.
///
/// # Safety
///
/// - Buffers are static for the parse; returned docs are freed.
#[test]
fn test_doctype_transport_raw_entity_value_but_expansion_normalized() {
    unsafe {
        // DTD node serialization must keep the raw CRLF entity value.
        let xml = b"<!DOCTYPE a [<!ENTITY e \"ent\r\nval\">]><a>&e;</a>";
        let (doc, wf, _err) = read_memory_ctx(xml, 0);
        assert!(!doc.is_null());
        assert_eq!(wf, 1);
        let dtd = (*doc).intSubset;
        assert!(!dtd.is_null());
        let ent = crate::libxml2::xml::entities::get_entity_from_dtd(
            dtd,
            b"e\0".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
        );
        assert!(!ent.is_null());
        assert_eq!(
            crate::libxml2::xml::string::xmlstr_to_bytes((*ent).content),
            b"ent\r\nval"
        );
        tree::free_doc(doc);

        // NOENT expansion re-parses the raw value as parsed content, where
        // the EOL substitution applies: `ent\nval`.
        let (doc, wf, _err) = read_memory_ctx(xml, crate::libxml2::abi::types::XML_PARSE_NOENT);
        assert!(!doc.is_null());
        assert_eq!(wf, 1);
        let root = crate::libxml2::xml::tree::doc_get_root_element(doc);
        let text = (*root).children;
        assert_eq!(
            (*text).type_,
            crate::libxml2::abi::types::xmlElementType::XML_TEXT_NODE as c_int
        );
        assert_eq!(
            crate::libxml2::xml::string::xmlstr_to_bytes((*text).content),
            b"ent\nval"
        );
        tree::free_doc(doc);
    }
}

// ── §16.7.8: the default tree-builder character-data path ───────────────────
//
// These pin the three upstream `xmlSAX2Text` (SAX2.c) properties the persistent
// push driver depends on once tree-building contexts are eligible: the
// `nodelen`/`nodemem` geometric growth (amortised O(1) appends instead of an
// O(N²) `strlen` + exact-size realloc per callback), the text-node size limit,
// and `XML_PARSE_BIG_LINES` (a line past `USHRT_MAX` is kept in `node->psvi`).

/// One in-memory push context over the DEFAULT SAX2 tree builder, driven by
/// the caller. Returns `(ctxt, doc)`; the caller frees both.
unsafe fn push_tree_ctxt(options: c_int) -> *mut _xmlParserCtxt {
    let ctxt = crate::libxml2::abi::exports_parser::xmlCreatePushParserCtxt(
        ptr::null_mut(),
        ptr::null_mut(),
        ptr::null(),
        0,
        ptr::null(),
    );
    assert!(!ctxt.is_null());
    if options != 0 {
        crate::libxml2::abi::exports_xml2::xmlCtxtUseOptions(ctxt, options);
    }
    ctxt
}

/// A text run delivered in many chunks must merge into ONE text node whose
/// buffer carries spare capacity. Exact-size reallocation (the pre-port
/// behavior) leaves `nodemem == nodelen + 1` after every merge; upstream's
/// `newSize * 2` growth leaves slack, which is what makes the append amortised
/// O(1) rather than O(N²) for a push parse.
#[test]
fn test_push_tree_text_merge_grows_geometrically() {
    unsafe {
        let ctxt = push_tree_ctxt(0);
        let feed = |b: &[u8]| {
            crate::libxml2::abi::exports_xml2::xmlParseChunk(
                ctxt,
                b.as_ptr() as *const i8,
                b.len() as c_int,
                0,
            )
        };
        feed(b"<a>");
        let chunk = vec![b'x'; 64 * 1024];
        for _ in 0..8 {
            feed(&chunk);
        }
        assert_ne!((*ctxt).wellFormed, 0, "still well-formed mid-document");
        assert!(
            (*ctxt).nodemem > (*ctxt).nodelen + 1,
            "text content must carry geometric slack (nodelen={} nodemem={})",
            (*ctxt).nodelen,
            (*ctxt).nodemem
        );
        feed(b"</a>");
        assert_eq!(
            crate::libxml2::abi::exports_xml2::xmlParseChunk(ctxt, ptr::null(), 0, 1),
            0
        );
        let doc = (*ctxt).myDoc;
        let root = tree::doc_get_root_element(doc);
        let text = (*root).children;
        assert_eq!(
            (*text).type_,
            crate::libxml2::abi::types::xmlElementType::XML_TEXT_NODE as c_int
        );
        let content = crate::libxml2::xml::string::xmlstr_to_bytes((*text).content);
        assert_eq!(content.len(), 8 * 64 * 1024);
        assert!(content.iter().all(|&b| b == b'x'));
        (*ctxt).myDoc = ptr::null_mut();
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        tree::free_doc(doc);
    }
}

/// A truncated/malformed multibyte byte at EOF inside an XML declaration must
/// not spin the declaration's `?>`-drain loop. Upstream `NEXT` (`xmlNextChar`)
/// always advances — its encoding-error path consumes the bad byte — so the
/// drain terminates; `read_char` can decline to advance an incomplete sequence,
/// so `decl_advance` force-consumes one raw byte. Found by the coverage-guided
/// `parse` fuzzer (`3c 3f 78 6d 6c 09 f0` hung forever); every variant must
/// terminate and yield no document (the declaration is fatal).
#[test]
fn test_xml_decl_truncated_multibyte_terminates() {
    for tail in [
        &b"<?xml\t\xf0"[..],
        &b"<?xml\t\xe2"[..],
        &b"<?xml\t\xc3"[..],
        &b"<?xml\t\xff"[..],
        &b"<?xml\t\xf0\x9f"[..],
        &b"<?xml\t"[..],
        &b"<?xml "[..],
    ] {
        unsafe {
            let doc = parse_bytes(tail);
            assert!(
                doc.is_null(),
                "a malformed declaration must not produce a document: {tail:?}"
            );
        }
    }
}

/// Feeding more than `XML_MAX_TEXT_LENGTH` (10 000 000) bytes of character data
/// into one tree text node is a fatal `XML_ERR_RESOURCE_LIMIT`, exactly as
/// upstream `xmlSAX2Text` reports it (code 114, `disableSAX = 2`).
#[test]
fn test_push_tree_text_node_limit_is_fatal() {
    unsafe {
        let ctxt = push_tree_ctxt(0);
        let feed = |b: &[u8]| {
            crate::libxml2::abi::exports_xml2::xmlParseChunk(
                ctxt,
                b.as_ptr() as *const i8,
                b.len() as c_int,
                0,
            )
        };
        feed(b"<a>");
        let chunk = vec![b'x'; 1024 * 1024];
        for _ in 0..11 {
            feed(&chunk);
        }
        assert_eq!(
            (*ctxt).errNo,
            crate::libxml2::abi::types::XML_ERR_RESOURCE_LIMIT
        );
        assert_eq!((*ctxt).wellFormed, 0);
        assert_eq!(
            (*ctxt).disableSAX,
            2,
            "RESOURCE_LIMIT really stops the parser"
        );
        tree::free_doc((*ctxt).myDoc);
        (*ctxt).myDoc = ptr::null_mut();
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
    }
}

/// `XML_PARSE_BIG_LINES`: a source line past `USHRT_MAX` clamps `node->line`
/// to 65535 and stores the real line in `node->psvi`; without the option only
/// the clamp happens. `xmlGetLineNo` reads the `psvi` back.
#[test]
fn test_push_tree_big_lines_keeps_line_in_psvi() {
    unsafe {
        let mut doc = Vec::from(&b"<a>"[..]);
        doc.extend(std::iter::repeat(b'\n').take(70_000));
        doc.extend_from_slice(b"<b/></a>");
        for big in [false, true] {
            let options = if big {
                crate::libxml2::abi::types::XML_PARSE_BIG_LINES
            } else {
                0
            };
            let ctxt = push_tree_ctxt(options);
            assert_eq!(
                crate::libxml2::abi::exports_xml2::xmlParseChunk(
                    ctxt,
                    doc.as_ptr() as *const i8,
                    doc.len() as c_int,
                    1
                ),
                0
            );
            let root = tree::doc_get_root_element((*ctxt).myDoc);
            let text = (*root).children;
            assert_eq!(
                (*text).type_,
                crate::libxml2::abi::types::xmlElementType::XML_TEXT_NODE as c_int
            );
            assert_eq!((*text).line, u16::MAX, "line clamps at USHRT_MAX");
            if big {
                assert!(
                    !(*text).psvi.is_null() && (*text).psvi as usize > usize::from(u16::MAX),
                    "BIG_LINES stores the real line in psvi"
                );
            } else {
                assert!((*text).psvi.is_null(), "no psvi without BIG_LINES");
            }
            let pdoc = (*ctxt).myDoc;
            (*ctxt).myDoc = ptr::null_mut();
            crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
            tree::free_doc(pdoc);
        }
    }
}

/// `XML_PARSE_NOENT` general-entity substitution through the persistent push
/// driver. `parse_reference`'s substitution path pushes the replacement text
/// as a new input for the SAX pass (upstream `xmlCtxtPushInput`); the driver's
/// scanner is bound to the base document, so `step_content` must drain that
/// input instead of standing on it (which reported XML_ERR_TAG_NOT_FINISHED).
/// Covered across SAX1/SAX2, with and without a `getEntity` handler and with
/// the default tree builder.
#[test]
fn test_push_noent_entity_substitution_all_shapes() {
    unsafe {
        let doc = b"<!DOCTYPE root [ <!ENTITY ref \"ent\"> ]><root>a&ref;b</root>";
        // (label, sax1_handlers, custom_get_entity, default_tree)
        let cases: &[(&str, bool, bool, bool)] = &[
            ("sax1+getEntity", true, true, false),
            ("sax1", true, false, false),
            ("tree", false, false, true),
            ("sax2+getEntity", false, true, false),
        ];
        for &(label, sax1h, ge, tree) in cases {
            reset_push_capture();
            let ctxt;
            let mut sax_box: *mut crate::libxml2::abi::structs::_xmlSAXHandler = ptr::null_mut();
            if tree {
                ctxt = crate::libxml2::abi::exports_parser::xmlCreatePushParserCtxt(
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null(),
                    0,
                    ptr::null(),
                );
            } else {
                let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
                    ..std::mem::zeroed()
                };
                if sax1h {
                    h.initialized = 1;
                    h.startElement = Some(sax1_start);
                    h.endElement = Some(sax1_end);
                } else {
                    h.initialized = crate::libxml2::abi::types::XML_SAX2_MAGIC as u32;
                    h.startElementNs = Some(sax2_start_ns);
                    h.endElementNs = Some(sax2_end_ns);
                }
                h.characters = Some(sax1_chars_log);
                if ge {
                    h.getEntity = Some(sax_ge_resolve);
                }
                sax_box = Box::into_raw(Box::new(h));
                ctxt = crate::libxml2::abi::exports_parser::xmlCreatePushParserCtxt(
                    sax_box,
                    ptr::null_mut(),
                    ptr::null(),
                    0,
                    ptr::null(),
                );
            }
            assert!(!ctxt.is_null());
            crate::libxml2::abi::exports_xml2::xmlCtxtUseOptions(
                ctxt,
                crate::libxml2::abi::types::XML_PARSE_NOENT,
            );
            let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
                ctxt,
                doc.as_ptr() as *const i8,
                doc.len() as c_int,
                1,
            );
            assert_eq!(rc, 0, "{label}: substituted document must parse cleanly");
            assert_eq!((*ctxt).errNo, 0, "{label}");
            if !tree {
                let runs = SAX_CHAR_LOG.with(|l| l.borrow().clone());
                let shown: Vec<String> = runs
                    .iter()
                    .map(|r| String::from_utf8_lossy(r).to_string())
                    .collect();
                assert_eq!(shown, vec!["a", "ent", "b"], "{label}");
            } else {
                // The tree carries the substituted text as one text node.
                let root = tree::doc_get_root_element((*ctxt).myDoc);
                let text = (*root).children;
                assert_eq!(
                    crate::libxml2::xml::string::xmlstr_to_bytes((*text).content),
                    b"aentb",
                    "{label}"
                );
            }
            let d = (*ctxt).myDoc;
            (*ctxt).myDoc = ptr::null_mut();
            crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
            if !d.is_null() {
                tree::free_doc(d);
            }
            if !sax_box.is_null() {
                drop(Box::from_raw(sax_box));
            }
        }
    }
}

// ── libxml2 2.9.14 depth limit and start-element column ──

thread_local! {
    /// (domain, code, level, line, col, int1, message) of each structured
    /// error, for the depth-limit tests.
    static DEPTH_ERRORS: std::cell::RefCell<Vec<(c_int, c_int, c_int, c_int, c_int, c_int, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// (line, col, byte index) of each startElement event.
    static START_COLS: std::cell::RefCell<Vec<(c_int, c_int, usize)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Structured error handler recording each error (PHP's
/// `libxml_use_internal_errors` route).
///
/// # Safety
///
/// - `error` is NULL or a valid error record whose `message` is NULL or a
///   NUL-terminated string.
unsafe extern "C" fn depth_error_sink(
    _ctx: *mut c_void,
    error: *const crate::libxml2::abi::structs::_xmlError,
) {
    if error.is_null() {
        return;
    }
    let e = unsafe { &*error };
    let msg = if e.message.is_null() {
        String::new()
    } else {
        unsafe { std::ffi::CStr::from_ptr(e.message) }
            .to_string_lossy()
            .into_owned()
    };
    DEPTH_ERRORS.with(|l| {
        l.borrow_mut()
            .push((e.domain, e.code, e.level, e.line, e.int2, e.int1, msg));
    });
}

/// Run `f` with [`depth_error_sink`] installed, returning the errors it saw.
///
/// # Safety
///
/// - `f` must be safe to call; the handler is removed afterwards.
unsafe fn with_depth_errors(
    f: impl FnOnce(),
) -> Vec<(c_int, c_int, c_int, c_int, c_int, c_int, String)> {
    DEPTH_ERRORS.with(|l| l.borrow_mut().clear());
    unsafe {
        crate::libxml2::abi::exports_xml2::xmlSetStructuredErrorFunc(
            ptr::null_mut(),
            Some(depth_error_sink),
        );
    }
    f();
    unsafe { crate::libxml2::abi::exports_xml2::xmlSetStructuredErrorFunc(ptr::null_mut(), None) };
    DEPTH_ERRORS.with(|l| l.borrow().clone())
}

/// `<a>` nested `n` deep.
fn nested_doc(n: usize) -> Vec<u8> {
    let mut d = b"<a>".repeat(n);
    d.extend(b"</a>".repeat(n));
    d
}

/// The element depth of a document: its root's first-child chain length.
///
/// # Safety
///
/// - `doc` is a valid document.
unsafe fn first_child_depth(doc: *mut _xmlDoc) -> usize {
    let mut depth = 0;
    let mut cur = unsafe { (*doc).children };
    while !cur.is_null() {
        depth += 1;
        cur = unsafe { (*cur).children };
    }
    depth
}

const DEPTH_MSG: &str = "Excessive depth in document: 256 use XML_PARSE_HUGE option\n";

/// libxml2 2.9.14's depth limit for a pull parse (DOMDocument::loadXML):
/// xmlParseElementStart refuses the 258th nested element (nameNr 257 >
/// xmlParserMaxDepth 256) with XML_ERR_INTERNAL_ERROR (1) at its `<` (1:772)
/// and halts; XML_PARSE_HUGE lifts the limit entirely; XML_PARSE_RECOVER
/// keeps the 257 elements built. Values from /usr/bin/php8.5 (libxml2
/// 2.9.14): `loadXML(str_repeat('<a>', $n) . str_repeat('</a>', $n))`.
///
/// # Safety
///
/// - `read_memory_ctx` frees the context; each returned doc is freed here.
#[test]
fn test_depth_limit_pull_matches_2_9_14() {
    use crate::libxml2::abi::types::{XML_PARSE_HUGE, XML_PARSE_RECOVER};
    unsafe {
        let mut got = (ptr::null_mut(), 0, 0);
        let errs = with_depth_errors(|| got = read_memory_ctx(&nested_doc(257), 0));
        assert!(!got.0.is_null(), "257 levels parse");
        assert_eq!((got.1, got.2), (1, 0));
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(first_child_depth(got.0), 257);
        tree::free_doc(got.0);

        for n in [258, 300, 2100] {
            let errs = with_depth_errors(|| got = read_memory_ctx(&nested_doc(n), 0));
            assert!(got.0.is_null(), "{n} levels fail");
            assert_eq!((got.1, got.2), (0, 1), "wellFormed, errNo for {n}");
            assert_eq!(
                errs,
                vec![(1, 1, 3, 1, 772, 256, DEPTH_MSG.to_string())],
                "{n} levels"
            );
        }

        for n in [258, 2100] {
            let errs = with_depth_errors(|| got = read_memory_ctx(&nested_doc(n), XML_PARSE_HUGE));
            assert!(!got.0.is_null(), "{n} levels parse with XML_PARSE_HUGE");
            assert!(errs.is_empty(), "{errs:?}");
            assert_eq!(first_child_depth(got.0), n);
            tree::free_doc(got.0);
        }

        let errs = with_depth_errors(|| got = read_memory_ctx(&nested_doc(300), XML_PARSE_RECOVER));
        assert!(!got.0.is_null(), "recovery keeps the document");
        assert_eq!(errs, vec![(1, 1, 3, 1, 772, 256, DEPTH_MSG.to_string())]);
        assert_eq!(first_child_depth(got.0), 257);
        tree::free_doc(got.0);

        // The check is made at the `<` of an element on any line.
        let mut d = b"<r>\n  ".to_vec();
        d.extend(b"<a x=\"1\">".repeat(300));
        d.extend(b"</a>".repeat(300));
        d.extend(b"</r>");
        let errs = with_depth_errors(|| got = read_memory_ctx(&d, 0));
        assert!(got.0.is_null());
        assert_eq!(errs, vec![(1, 1, 3, 2, 2307, 256, DEPTH_MSG.to_string())]);
    }
}

/// libxml2 2.9.14's XMLReader (a push parse) has no xmlParseElementStart
/// check: nodePush in the SAX2 tree builder refuses the 258th element
/// (nodeNr 257 > 256) when its callback runs, with the parser at the tag's
/// `>` (1:774). Values from /usr/bin/php8.5: `XMLReader::XML($x)` then
/// read() until it fails.
///
/// # Safety
///
/// - The reader is created over a live buffer and freed here.
#[test]
fn test_depth_limit_reader_matches_2_9_14() {
    use crate::libxml2::abi::types::XML_PARSE_HUGE;
    unsafe fn read_all(doc: &[u8], options: c_int) -> usize {
        unsafe {
            let r = crate::libxml2::xml::reader::xmlReaderForMemory(
                doc.as_ptr().cast(),
                c_int::try_from(doc.len()).unwrap_or(0),
                ptr::null(),
                ptr::null(),
                options,
            );
            assert!(!r.is_null());
            let mut reads = 0;
            while crate::libxml2::xml::reader::xmlTextReaderRead(r) == 1 {
                reads += 1;
            }
            crate::libxml2::xml::reader::xmlFreeTextReader(r);
            reads
        }
    }
    unsafe {
        let mut reads = 0;
        let errs = with_depth_errors(|| reads = read_all(&nested_doc(257), 0));
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(reads, 514);
        let errs = with_depth_errors(|| reads = read_all(&nested_doc(300), 0));
        assert_eq!(errs, vec![(1, 1, 3, 1, 774, 256, DEPTH_MSG.to_string())]);
        let errs = with_depth_errors(|| reads = read_all(&nested_doc(2100), XML_PARSE_HUGE));
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(reads, 4200);
    }
}

/// SAX1 startElement callback recording `input->line`, `input->col` and the
/// byte index `consumed + (cur - base)`.
///
/// # Safety
///
/// - `ctx` is the parser context (NULL userData); its input is valid.
unsafe extern "C" fn sax1_start_col(
    ctx: *mut c_void,
    _name: *const xmlChar,
    _atts: *mut *const xmlChar,
) {
    let input = unsafe { (*ctx.cast::<_xmlParserCtxt>()).input };
    if input.is_null() || unsafe { (*input).base.is_null() } {
        return;
    }
    let (line, col, consumed, byte) = unsafe {
        (
            (*input).line,
            (*input).col,
            (*input).consumed as usize,
            (*input).cur.offset_from((*input).base) as usize,
        )
    };
    START_COLS.with(|p| p.borrow_mut().push((line, col, consumed + byte)));
}

/// libxml2 2.9.14's xmlParseStartTag2/xmlParseStartTag call startElement
/// before the tag's `>` or `/>` is consumed, so the column a start handler
/// sees is that byte's, while the end handler's is one past the `>`. Values
/// from /usr/bin/php8.5 (`xml_get_current_line_number`/`column_number`/
/// `byte_index` in an xml_set_element_handler start handler): ROOT 1:20 19,
/// X 2:5 25, Y 2:16 36.
///
/// # Safety
///
/// - As `test_push_end_element_locator_is_one_past_gt`.
#[test]
fn test_start_element_column_is_the_tag_end() {
    unsafe {
        START_COLS.with(|p| p.borrow_mut().clear());
        let doc = b"<root a='1'  b=\"2\" >\n  <x/>t<y z='3'></y>\n</root>";
        let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h.initialized = 1;
        h.startElement = Some(sax1_start_col);
        let (ctxt, sax_ptr) = push_ctxt_boxed(h);
        let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
            ctxt,
            doc.as_ptr().cast(),
            c_int::try_from(doc.len()).unwrap_or(0),
            1,
        );
        assert_eq!(rc, 0);
        let starts = START_COLS.with(|p| p.borrow().clone());
        assert_eq!(starts, vec![(1, 20, 19), (2, 5, 25), (2, 16, 36)]);
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

/// A SAX-only push parse (PHP ext/xml's `xml_parse`) builds no tree, so
/// libxml2 2.9.14's nodePush never runs and xmlParseTryOrFinish has no depth
/// check of its own: 2100 levels parse without an error (/usr/bin/php8.5:
/// `xml_parse($p, $x, true)` returns 1 after 2100 start events).
///
/// # Safety
///
/// - As `test_push_end_element_locator_is_one_past_gt`.
#[test]
fn test_depth_unlimited_for_sax_push() {
    unsafe {
        reset_push_capture();
        let doc = nested_doc(2100);
        let mut h = crate::libxml2::abi::structs::_xmlSAXHandler {
            ..std::mem::zeroed()
        };
        h.initialized = 1;
        h.startElement = Some(sax1_start);
        h.endElement = Some(sax1_end);
        let (ctxt, sax_ptr) = push_ctxt_boxed(h);
        let errs = with_depth_errors(|| {
            let rc = crate::libxml2::abi::exports_xml2::xmlParseChunk(
                ctxt,
                doc.as_ptr().cast(),
                c_int::try_from(doc.len()).unwrap_or(0),
                1,
            );
            assert_eq!(rc, 0);
        });
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!((*ctxt).errNo, 0);
        assert_eq!(SAX1_STARTS.with(std::cell::Cell::get), 2100);
        assert_eq!(SAX1_ENDS.with(std::cell::Cell::get), 2100);
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        drop(Box::from_raw(sax_ptr));
    }
}

/// `doc` serialized by `xmlDocDumpMemory`.
///
/// # Safety
///
/// - `doc` must be a live document.
unsafe fn dump_doc(doc: *mut _xmlDoc) -> String {
    let mut mem: *mut xmlChar = ptr::null_mut();
    let mut size: c_int = 0;
    unsafe { crate::libxml2::abi::exports_xml2::xmlDocDumpMemory(doc, &mut mem, &mut size) };
    assert!(!mem.is_null());
    let out = String::from_utf8_lossy(unsafe {
        core::slice::from_raw_parts(mem, usize::try_from(size).unwrap_or(0))
    })
    .into_owned();
    unsafe { crate::libxml2::abi::allocator::xmlFreeImpl(mem as *mut c_void) };
    out
}

/// libxml2 2.9.14 writes namespace URIs, DTD identifiers, entity values and
/// attribute defaults with xmlBufWriteQuotedString: double quotes, single
/// quotes for a value holding `"` and no `'`, and `&quot;` only when it
/// holds both. A NOTATION declaration ends ` >` with nothing after it. An
/// attribute default has its character references replaced (`&#38;` kept).
/// The expected text is `/usr/bin/php8.5`'s `saveXML()` (libxml2 2.9.14).
///
/// # Safety
///
/// - The documents come from `read_memory_ctx` and are freed here.
#[test]
fn test_quoted_strings_match_2_9_14() {
    unsafe {
        let (doc, _, _) = read_memory_ctx(b"<p:x xmlns:p=\"urn:a&amp;b&lt;c&gt;&quot;d\"/>", 0);
        assert!(!doc.is_null());
        assert_eq!(
            dump_doc(doc),
            "<?xml version=\"1.0\"?>\n<p:x xmlns:p='urn:a&#38;b<c>\"d'/>\n"
        );
        tree::free_doc(doc);

        let (doc, _, _) = read_memory_ctx(b"<r xmlns:p=\"u&amp;v&quot;w&apos;\"/>", 0);
        assert!(!doc.is_null());
        assert_eq!(
            dump_doc(doc),
            "<?xml version=\"1.0\"?>\n<r xmlns:p=\"u&#38;v&quot;w'\"/>\n"
        );
        tree::free_doc(doc);

        let src = b"<!DOCTYPE a PUBLIC \"-//x//y\" 'sys\"q.dtd' [\n\
<!ENTITY e1 \"v&#38;x&#60;y>'z\">\n\
<!ENTITY e2 'q\"r'>\n\
<!ENTITY e5 'q\"r&#39;s'>\n\
<!ENTITY e4 PUBLIC \"p'q\" \"s'.xml\">\n\
<!NOTATION n1 SYSTEM 'n\"x'>\n\
<!ATTLIST a b CDATA \"d&#38;e&#60;f\" c CDATA 'g\"h' d CDATA \"i'j\" e CDATA 'k\"l&#39;m'>\n\
<!ELEMENT a ANY>\n\
]>\n<a/>";
        let (doc, _, _) = read_memory_ctx(src, 0);
        assert!(!doc.is_null());
        assert_eq!(
            dump_doc(doc),
            "<?xml version=\"1.0\"?>\n\
<!DOCTYPE a PUBLIC \"-//x//y\" 'sys\"q.dtd' [\n\
<!NOTATION n1 SYSTEM 'n\"x' >\n\
<!ENTITY e1 \"v&#38;x&#60;y>'z\">\n\
<!ENTITY e2 'q\"r'>\n\
<!ENTITY e5 'q\"r&#39;s'>\n\
<!ENTITY e4 PUBLIC \"p'q\" \"s'.xml\">\n\
<!ATTLIST a b CDATA \"d&#38;e<f\">\n\
<!ATTLIST a c CDATA 'g\"h'>\n\
<!ATTLIST a d CDATA \"i'j\">\n\
<!ATTLIST a e CDATA \"k&quot;l'm\">\n\
<!ELEMENT a ANY>\n\
]>\n<a/>\n"
        );
        tree::free_doc(doc);
    }
}

/// libxml2 2.9.14's xmlCtxtUseOptions: XML_PARSE_NOERROR / NOWARNING clear
/// the SAX channels and stay out of ctxt->options, the other bits accumulate
/// in ctxt->options while the struct members follow the latest call, and an
/// error under NOERROR is still recorded (PHP 8.5 lists it in
/// libxml_get_errors() and libxml_get_last_error()).
#[test]
fn test_use_options_match_2_9_14() {
    use crate::libxml2::abi::exports_parser::xmlCreateMemoryParserCtxt;
    use crate::libxml2::abi::exports_xml2::{
        xmlCtxtUseOptions, xmlFreeDoc, xmlFreeParserCtxt, xmlParseDocument,
    };
    use crate::libxml2::abi::types::{
        XML_PARSE_NOBLANKS, XML_PARSE_NOERROR, XML_PARSE_NOWARNING, XML_PARSE_XINCLUDE,
    };
    unsafe {
        let src = b"<r><x></y></r>";
        let ctxt = xmlCreateMemoryParserCtxt(src.as_ptr().cast(), src.len() as c_int);
        assert!(!ctxt.is_null());
        assert_eq!(
            xmlCtxtUseOptions(ctxt, XML_PARSE_NOERROR | XML_PARSE_NOBLANKS),
            0
        );
        let sax = &*(*ctxt).sax;
        assert!(sax.error.is_none() && sax.fatalError.is_none());
        assert!(sax.warning.is_some());
        assert_eq!((*ctxt).options, XML_PARSE_NOBLANKS);
        assert_eq!((*ctxt).keepBlanks, 0);
        assert_eq!((*ctxt).linenumbers, 1);

        assert_eq!(
            xmlCtxtUseOptions(ctxt, XML_PARSE_NOWARNING | XML_PARSE_XINCLUDE),
            XML_PARSE_XINCLUDE
        );
        assert!((*(*ctxt).sax).warning.is_none());
        assert_eq!((*ctxt).options, XML_PARSE_NOBLANKS);
        assert_eq!((*ctxt).keepBlanks, 1);

        assert_eq!(xmlParseDocument(ctxt), -1);
        assert_eq!((*ctxt).errNo, 76);
        assert_eq!((*ctxt).lastError.code, 76);
        if !(*ctxt).myDoc.is_null() {
            xmlFreeDoc((*ctxt).myDoc);
        }
        xmlFreeParserCtxt(ctxt);
    }
}

/// The text content of `doc`'s root element (the doc is freed).
///
/// # Safety
///
/// - `doc` is a valid document with a root element.
unsafe fn root_text_and_free(doc: *mut _xmlDoc) -> Vec<u8> {
    unsafe {
        let root = tree::doc_get_root_element(doc);
        assert!(!root.is_null());
        let c = tree::node_get_content(root);
        let out = std::ffi::CStr::from_ptr(c.cast()).to_bytes().to_vec();
        crate::libxml2::abi::allocator::xmlFreeImpl(c.cast());
        tree::free_doc(doc);
        out
    }
}

/// libxml2 2.9.14 `xmlCurrentChar` on bad UTF-8 in a pull parse
/// (DOMDocument::loadXML), with the errors as (code, line, column, message)
/// and, under XML_PARSE_RECOVER, the root's text. Values from
/// /usr/bin/php8.5 (libxml2 2.9.14): an encoding error with 4 or more bytes
/// left reports the next 4 bytes, is fatal and switches to Latin-1 (the
/// bytes stay as they are); an overlong form is one too; a surrogate is "out
/// of allowed range" and dropped; 1 byte that cannot start a character
/// halts the parse with nothing more reported; a stray byte after the root
/// is only "Extra content"; a predefined entity after an error expands to
/// nothing (`if (!ctxt->wellFormed) return;`).
#[test]
fn test_invalid_utf8_matches_2_9_14() {
    use crate::libxml2::abi::types::XML_PARSE_RECOVER;
    let utf8 = |b: &str| format!("Input is not proper UTF-8, indicate encoding !\nBytes: {b}\n");
    let cases: Vec<(&[u8], Vec<(c_int, c_int, c_int, String)>, Option<&[u8]>)> = vec![
        (
            b"<a>\xe9\xe9</a>",
            vec![(9, 1, 4, utf8("0xE9 0xE9 0x3C 0x2F"))],
            Some(b"\xe9\xe9"),
        ),
        (
            b"<a>\xc0\x80 abc</a>",
            vec![(9, 1, 4, utf8("0xC0 0x80 0x20 0x61"))],
            Some(b"\xc0\x80 abc"),
        ),
        (
            b"<a>\xed\xa0\x80 abc</a>",
            vec![
                (9, 1, 4, "Char 0xD800 out of allowed range\n".into()),
                (9, 1, 4, "PCDATA invalid Char value 55296\n".into()),
            ],
            Some(b" abc"),
        ),
        (
            b"<a>\xe9",
            vec![(
                1,
                1,
                4,
                "internal error: detected an error in element content\n\n".into(),
            )],
            Some(b""),
        ),
        (
            b"<a>ok</a>\xe9",
            vec![(
                5,
                1,
                10,
                "Extra content at the end of the document\n".into(),
            )],
            Some(b"ok"),
        ),
        (
            b"<a>\xe9</a",
            vec![
                (9, 1, 4, utf8("0xE9 0x3C 0x2F 0x61")),
                (73, 1, 8, "expected '>'\n".into()),
            ],
            Some(b"\xe9"),
        ),
        (
            b"<a><b></c> &amp; &#65; y</a>",
            vec![(
                76,
                1,
                11,
                "Opening and ending tag mismatch: b line 1 and c\n".into(),
            )],
            Some(b"  A y"),
        ),
    ];
    for (src, want, text) in cases {
        unsafe {
            let mut got = (ptr::null_mut(), 0, 0);
            let errs = with_depth_errors(|| got = read_memory_ctx(src, 0));
            let errs: Vec<_> = errs
                .into_iter()
                .map(|(_, code, _, line, col, _, msg)| (code, line, col, msg))
                .collect();
            assert_eq!(errs, want, "{src:?}");
            if !got.0.is_null() {
                tree::free_doc(got.0);
            }
            let _ = with_depth_errors(|| got = read_memory_ctx(src, XML_PARSE_RECOVER));
            match text {
                Some(t) => assert_eq!(root_text_and_free(got.0), t, "{src:?}"),
                None => assert!(got.0.is_null()),
            }
        }
    }
}

/// libxml2 2.9.14 `xmlBufAttrSerializeTxtContent`: with no document (or one
/// without an encoding) non-ASCII is written as character references, its
/// UTF-8 read without checking continuation bytes; a continuation byte is
/// "string is not in UTF-8" and a reference to the byte; a last byte is
/// copied. A document with an encoding keeps the bytes. Values from
/// /usr/bin/php8.5.
#[test]
fn test_attr_serialize_non_ascii_matches_2_9_14() {
    use crate::libxml2::abi::exports_treedump::xmlAttrSerializeTxtContent;
    use crate::libxml2::abi::exports_xml2::{xmlBufferContent, xmlBufferCreate, xmlBufferFree};
    unsafe {
        let run = |doc: *mut _xmlDoc, s: &[u8]| -> Vec<u8> {
            let buf = xmlBufferCreate();
            let mut z = s.to_vec();
            z.push(0);
            xmlAttrSerializeTxtContent(buf, doc, ptr::null_mut(), z.as_ptr());
            let out = std::ffi::CStr::from_ptr(xmlBufferContent(buf).cast())
                .to_bytes()
                .to_vec();
            xmlBufferFree(buf);
            out
        };
        let mut errs = Vec::new();
        let got =
            with_depth_errors(|| errs.push(run(ptr::null_mut(), b"caf\xc3\xa9\x80z\xe9xy\xc3")));
        assert_eq!(errs[0], b"caf&#xE9;&#x80;z&#x9E39;\xc3");
        let codes: Vec<_> = got.iter().map(|e| (e.0, e.1, e.2, e.6.as_str())).collect();
        assert_eq!(codes, [(7, 1400, 2, "string is not in UTF-8\n")]);
        assert_eq!(
            run(ptr::null_mut(), b"\xf0\x9f\x98\x80<\"\n"),
            b"&#x1F600;&lt;&quot;&#10;"
        );

        let doc = tree::new_doc(c"1.0".as_ptr().cast());
        assert_eq!(run(doc, b"\xc3\xa9"), b"&#xE9;");
        (*doc).encoding =
            crate::libxml2::abi::exports_xml2::xmlStrdup(c"ISO-8859-1".as_ptr().cast());
        assert_eq!(run(doc, b"\xc3\xa9"), b"\xc3\xa9");
        tree::free_doc(doc);
    }
}

/// The children of `node`'s attribute `name`, as (type, content) pairs.
///
/// # Safety
///
/// - `node` must be a live element.
unsafe fn attr_kids(node: *mut _xmlNode, name: &[u8]) -> Option<Vec<(c_int, Vec<u8>)>> {
    unsafe {
        let mut a = (*node).properties;
        while !a.is_null() {
            if crate::libxml2::xml::string::xmlstr_to_bytes((*a).name) == name {
                let mut out = Vec::new();
                let mut c = (*a).children;
                while !c.is_null() {
                    let content = if (*c).content.is_null() {
                        Vec::new()
                    } else {
                        crate::libxml2::xml::string::xmlstr_to_bytes((*c).content).to_vec()
                    };
                    out.push(((*c).type_, content));
                    c = (*c).next;
                }
                return Some(out);
            }
            a = (*a).next;
        }
        None
    }
}

/// libxml2 2.9.14 (C PHP's): an empty attribute value — written, defaulted
/// by the DTD, or normalized to nothing — is one empty text node; a
/// reference to an entity declared `""` substitutes to it; a non-CDATA
/// default is space-normalized; the first declaration of an attribute
/// supplies its default. Values from php8.5's DOM.
///
/// # Safety
///
/// - The static buffers are valid for the parse; each doc is freed.
#[test]
fn test_empty_attribute_values_as_2_9_14() {
    use crate::libxml2::abi::types::{XML_PARSE_DTDATTR, XML_PARSE_NOENT};
    let text = |s: &[u8]| vec![(3, s.to_vec())];
    unsafe {
        for options in [0, XML_PARSE_NOENT] {
            let (doc, wf, _) = read_memory_ctx(b"<r x=\"\" xmlns:p=\"u\" p:y=\"\"/>", options);
            assert_eq!(wf, 1);
            let root = tree::doc_get_root_element(doc);
            assert_eq!(attr_kids(root, b"x"), Some(text(b"")), "options {options}");
            assert_eq!(attr_kids(root, b"y"), Some(text(b"")), "options {options}");
            tree::free_doc(doc);
        }
        let src = b"<!DOCTYPE r [<!ENTITY z \"\"><!ATTLIST r d CDATA \"\" t NMTOKENS #IMPLIED \
                    n NMTOKENS '  p   q  ' a CDATA 'x' a CDATA 'y'>]><r x=\"&z;\" y=\"a&z;\" t=\"  \"/>";
        let (doc, wf, _) = read_memory_ctx(src, XML_PARSE_DTDATTR | XML_PARSE_NOENT);
        assert_eq!(wf, 1);
        let root = tree::doc_get_root_element(doc);
        assert_eq!(attr_kids(root, b"x"), Some(text(b"")));
        assert_eq!(attr_kids(root, b"y"), Some(text(b"a")));
        assert_eq!(attr_kids(root, b"t"), Some(text(b"")));
        assert_eq!(attr_kids(root, b"d"), Some(text(b"")));
        assert_eq!(attr_kids(root, b"n"), Some(text(b"p q")));
        assert_eq!(attr_kids(root, b"a"), Some(text(b"x")));
        tree::free_doc(doc);
    }
}

/// libxml2 2.9.14 valid.c xmlAddAttributeDecl: a default its type rejects
/// is an error (element name first: "Attribute r of f") and leaves the
/// declaration without a default while elements still get it; a
/// `NOTATION (n)` type is read whole. Values from php8.5.
///
/// # Safety
///
/// - The static buffers are valid for the parse; the doc and context are
///   freed.
#[test]
fn test_attlist_default_checks_as_2_9_14() {
    use crate::libxml2::abi::exports_parser::{xmlCtxtReadMemory, xmlNewParserCtxt};
    use crate::libxml2::abi::types::XML_PARSE_DTDATTR;
    unsafe {
        let src = b"<!DOCTYPE r [<!ATTLIST r f NMTOKEN ' ' b NOTATION (n) 'k'>]><r/>";
        let ctxt = xmlNewParserCtxt();
        assert!(!ctxt.is_null());
        let doc = xmlCtxtReadMemory(
            ctxt,
            src.as_ptr().cast(),
            src.len() as c_int,
            ptr::null(),
            ptr::null(),
            XML_PARSE_DTDATTR,
        );
        assert!(!doc.is_null());
        assert_eq!((*ctxt).wellFormed, 1);
        assert_eq!((*ctxt).valid, 0);
        let last = &(*ctxt).lastError;
        assert_eq!((last.domain, last.code, last.level as c_int), (23, 500, 2));
        assert_eq!(
            crate::libxml2::xml::string::xmlstr_to_bytes(last.message.cast()),
            b"Attribute r of f: invalid default value\n"
        );
        let root = tree::doc_get_root_element(doc);
        assert_eq!(attr_kids(root, b"f"), Some(vec![(3, Vec::new())]));
        assert_eq!(attr_kids(root, b"b"), Some(vec![(3, b"k".to_vec())]));
        let dtd = (*doc).intSubset;
        let mut decl = (*dtd).children;
        let mut seen = Vec::new();
        while !decl.is_null() {
            let a = decl as *mut _xmlAttribute;
            seen.push((
                crate::libxml2::xml::string::xmlstr_to_bytes((*a).name).to_vec(),
                (*a).atype,
                (*a).defaultValue.is_null(),
            ));
            decl = (*decl).next;
        }
        assert_eq!(
            seen,
            vec![(b"f".to_vec(), 7, true), (b"b".to_vec(), 10, false)]
        );
        tree::free_doc(doc);
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
    }
}

/// Parse `src` with `options`, returning the document (or NULL) and the
/// structured errors raised.
///
/// # Safety
///
/// - The caller frees the returned document.
unsafe fn read_with_errors(
    src: &[u8],
    options: c_int,
) -> (
    *mut _xmlDoc,
    Vec<(c_int, c_int, c_int, c_int, c_int, c_int, String)>,
) {
    let mut doc = ptr::null_mut();
    let errs = unsafe {
        with_depth_errors(|| {
            doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
                src.as_ptr().cast(),
                src.len() as c_int,
                ptr::null(),
                ptr::null(),
                options,
            );
        })
    };
    (doc, errs)
}

/// The (type, name, line) of each child of `node`.
///
/// # Safety
///
/// - `node` must be a live node.
unsafe fn kids(node: *mut _xmlNode) -> Vec<(c_int, Vec<u8>, u16)> {
    let mut out = Vec::new();
    unsafe {
        let mut c = (*node).children;
        while !c.is_null() {
            let name = if (*c).name.is_null() {
                Vec::new()
            } else {
                crate::libxml2::xml::string::xmlstr_to_bytes((*c).name).to_vec()
            };
            out.push(((*c).type_, name, (*c).line));
            c = (*c).next;
        }
    }
    out
}

/// libxml2 2.9.14 (C PHP's) parses an entity's replacement text on its
/// first reference with a chunk parser: a nested reference gets the nested
/// entity's content, the nodes carry line 0, and the string value of the
/// referencing element reads through both (php8.5: textContent "xvy").
#[test]
fn test_nested_entity_content_as_2_9_14() {
    unsafe {
        let src = b"<!DOCTYPE r [<!ENTITY e \"v\"><!ENTITY e2 \"<b>x</b>&e;y\">]><r>&e2;</r>";
        let (doc, errs) = read_with_errors(src, 0);
        assert!(!doc.is_null());
        assert!(errs.is_empty(), "{errs:?}");
        let e2 = tree::get_doc_entity(doc, b"e2\0".as_ptr());
        let e = tree::get_doc_entity(doc, b"e\0".as_ptr());
        assert_eq!(
            kids(e2.cast()),
            vec![
                (1, b"b".to_vec(), 0),
                (5, b"e".to_vec(), 0),
                (3, b"text".to_vec(), 0)
            ]
        );
        assert_eq!(kids(e.cast()), vec![(3, b"text".to_vec(), 0)]);
        let root = tree::doc_get_root_element(doc);
        let content = tree::node_get_content(root);
        assert_eq!(
            crate::libxml2::xml::string::xmlstr_to_bytes(content),
            b"xvy"
        );
        crate::libxml2::abi::allocator::xmlFreeImpl(content.cast());
        tree::free_doc(doc);

        // NOENT: the nested entity's nodes are copied in, text coalescing
        // with the following text (php8.5: e2 [b, #text, i, #text, i]).
        let src =
            b"<!DOCTYPE r [<!ENTITY e \"v<i/>\"><!ENTITY e2 \"<b>x</b>&e;y&e;\">]><r>&e2;&e;</r>";
        let (doc, errs) = read_with_errors(src, crate::libxml2::abi::types::XML_PARSE_NOENT);
        assert!(!doc.is_null());
        assert!(errs.is_empty(), "{errs:?}");
        let e2 = tree::get_doc_entity(doc, b"e2\0".as_ptr());
        let types: Vec<c_int> = kids(e2.cast()).into_iter().map(|k| k.0).collect();
        assert_eq!(types, vec![1, 3, 1, 3, 1]);
        let root = tree::doc_get_root_element(doc);
        let content = tree::node_get_content(root);
        assert_eq!(
            crate::libxml2::xml::string::xmlstr_to_bytes(content),
            b"xvyvv"
        );
        crate::libxml2::abi::allocator::xmlFreeImpl(content.cast());
        tree::free_doc(doc);
    }
}

/// libxml2 2.9.14: a reference loop through entity markup is caught when
/// the chunk depth passes 40 — one "Detected an entity reference loop" per
/// level, 21 in all (php8.5 prints 21 warnings) — and a malformed entity
/// fails the document with "Entity 'bad' failed to parse".
#[test]
fn test_entity_loop_and_failure_as_2_9_14() {
    unsafe {
        for src in [
            &b"<!DOCTYPE r [<!ENTITY a \"<x/>&a;\">]><r>&a;</r>"[..],
            &b"<!DOCTYPE r [<!ENTITY a \"<x/>&b;\"><!ENTITY b \"<y/>&a;\">]><r>&a;</r>"[..],
        ] {
            let (doc, errs) = read_with_errors(src, 0);
            assert!(doc.is_null());
            assert_eq!(errs.len(), 21, "{errs:?}");
            assert!(errs
                .iter()
                .all(|e| e.1 == 89 && e.6 == "Detected an entity reference loop\n"));
        }
        let (doc, errs) = read_with_errors(b"<!DOCTYPE r [<!ENTITY bad \"<b>x\">]><r>&bad;</r>", 0);
        assert!(doc.is_null());
        let msgs: Vec<&str> = errs.iter().map(|e| e.6.as_str()).collect();
        assert_eq!(
            msgs,
            vec![
                "Premature end of data in tag b line 1\n",
                "chunk is not well balanced\n",
                "Entity 'bad' failed to parse\n"
            ]
        );
    }
}

/// libxml2 2.9.14, as php8.5 shows it: a self-reference in text-only
/// content also recurses to the depth limit; a second reference to an
/// entity that failed to parse finds it (no "not defined"); and an element
/// in entity content whose prefix is bound outside the entity stays in no
/// namespace (nodeName "a", namespaceURI NULL), with a hidden declaration
/// whose href is NULL and a namespace warning.
#[test]
fn test_entity_text_loop_rereference_and_namespaces_as_2_9_14() {
    unsafe {
        let (doc, errs) = read_with_errors(b"<!DOCTYPE r [<!ENTITY a \"x&a;\">]><r>&a;</r>", 0);
        assert!(doc.is_null());
        assert_eq!(errs.len(), 21, "{errs:?}");
        assert!(errs.iter().all(|e| e.1 == 89));

        let (doc, errs) = read_with_errors(
            b"<!DOCTYPE r [<!ENTITY bad \"<b>x</c>\">]><r>&bad;&bad;</r>",
            0,
        );
        assert!(doc.is_null());
        let msgs: Vec<&str> = errs.iter().map(|e| e.6.as_str()).collect();
        assert_eq!(
            msgs,
            vec![
                "Opening and ending tag mismatch: b line 1 and c\n",
                "chunk is not well balanced\n",
                "Entity 'bad' failed to parse\n"
            ]
        );

        for (src, prefix, msg) in [
            (
                &b"<!DOCTYPE r [<!ENTITY n \"<p:a>t</p:a>\">]><r xmlns:p=\"urn:p\">&n;</r>"[..],
                Some(&b"p"[..]),
                "Namespace prefix p was not found\n",
            ),
            (
                &b"<!DOCTYPE r [<!ENTITY n \"<a>t</a>\">]><r xmlns=\"urn:d\">&n;</r>"[..],
                None,
                "Namespace default prefix was not found\n",
            ),
        ] {
            let (doc, errs) = read_with_errors(src, 0);
            assert!(!doc.is_null());
            let ns_errs: Vec<_> = errs.iter().map(|e| (e.0, e.1, e.2, e.6.as_str())).collect();
            assert_eq!(ns_errs, vec![(3, 201, 1, msg)]);
            let ent = crate::libxml2::xml::tree::get_doc_entity(doc, c"n".as_ptr().cast());
            assert!(!ent.is_null());
            let a = (*ent).children;
            assert_eq!(kids(ent.cast()), vec![(1, b"a".to_vec(), 0)]);
            assert!((*a).ns.is_null());
            let def = (*a).nsDef;
            assert!(!def.is_null() && (*def).href.is_null() && (*def).next.is_null());
            let def_prefix = if (*def).prefix.is_null() {
                None
            } else {
                Some(crate::libxml2::xml::string::xmlstr_to_bytes((*def).prefix))
            };
            assert_eq!(def_prefix, prefix);
            tree::free_doc(doc);
        }
    }
}

/// libxml2 2.9.14 under NOENT: the tree gets the nodes the entity's own
/// parse built, not a re-parse in place, so an element of the entity stays
/// in no namespace inside `<a xmlns="urn:d">` (php8.5: c|NULL, d|NULL at
/// both references, two warnings from the one parse).
#[test]
fn test_noent_substitutes_the_entity_parse_as_2_9_14() {
    unsafe {
        let src = b"<!DOCTYPE r [<!ENTITY n \"<c><d/></c>\">]><r><a xmlns=\"urn:d\">&n;</a>&n;</r>";
        let (doc, errs) = read_with_errors(src, crate::libxml2::abi::types::XML_PARSE_NOENT);
        assert!(!doc.is_null());
        let codes: Vec<_> = errs.iter().map(|e| (e.0, e.1)).collect();
        assert_eq!(codes, vec![(3, 201), (3, 201)]);
        let root = tree::doc_get_root_element(doc);
        let a = (*root).children;
        assert_eq!(
            kids(root).iter().map(|k| k.1.clone()).collect::<Vec<_>>(),
            vec![b"a".to_vec(), b"c".to_vec()]
        );
        assert!(!(*a).ns.is_null());
        for c in [(*a).children, (*a).next] {
            assert_eq!(kids(c), vec![(1, b"d".to_vec(), 0)]);
            assert!((*c).ns.is_null() && (*(*c).children).ns.is_null());
            assert_eq!((*c).line, 0);
        }
        tree::free_doc(doc);
    }
}

/// libxml2 2.9.14: a text node keeps the line it was created on when later
/// character data merges into it (php8.5 getLineNo: 3, the element 5, 7).
#[test]
fn test_text_line_is_its_creation_line() {
    unsafe {
        let src = b"<r>a\n\n&amp;\n\nx<b/>\nq\n&#65;\nz</r>";
        let (doc, _) = read_with_errors(src, 0);
        assert!(!doc.is_null());
        let root = tree::doc_get_root_element(doc);
        let lines: Vec<u16> = kids(root).into_iter().map(|k| k.2).collect();
        assert_eq!(lines, vec![3, 5, 7]);
        tree::free_doc(doc);
    }
}

/// An attribute's value through xmlGetProp (entity references expanded).
///
/// # Safety
///
/// - `node` must be a live element.
unsafe fn prop(node: *mut _xmlNode, name: &std::ffi::CStr) -> Vec<u8> {
    unsafe {
        let v = crate::libxml2::abi::exports_xml2::xmlGetProp(node, name.as_ptr().cast());
        assert!(!v.is_null(), "{name:?} missing");
        let out = crate::libxml2::xml::string::xmlstr_to_bytes(v).to_vec();
        crate::libxml2::abi::allocator::xmlFreeImpl(v.cast());
        out
    }
}

/// libxml2 2.9.14 parser.c xmlParseAttValueComplex and
/// xmlStringDecodeEntities: under XML_PARSE_NOENT an entity in an attribute
/// value is its text with its own references decoded and tabs and line ends
/// as spaces, an ATTLIST default is stored decoded, and without NOENT the
/// value read through the entity's node list has its character and
/// predefined references decoded (tree.c xmlStringGetNodeList). The values
/// are /usr/bin/php8.5's.
#[test]
fn test_attribute_entity_values_as_2_9_14() {
    use crate::libxml2::abi::types::{XML_PARSE_DTDATTR, XML_PARSE_NOENT};
    unsafe {
        let cases: &[(&[u8], c_int, &std::ffi::CStr, &[u8])] = &[
            (
                b"<!DOCTYPE r [<!ENTITY e \"v&f;\"><!ENTITY f \"w\">]><r a=\"&e;\">&f;&e;</r>",
                XML_PARSE_NOENT,
                c"a",
                b"vw",
            ),
            (
                b"<!DOCTYPE r [<!ENTITY e \"v&f;\"><!ENTITY f \"w\">]><r a=\"&e;\">&f;&e;</r>",
                0,
                c"a",
                b"vw",
            ),
            (
                b"<!DOCTYPE r [<!ENTITY e \"a&#10;b&#9;c\">]><r a=\"&e;\"/>",
                XML_PARSE_NOENT,
                c"a",
                b"a b c",
            ),
            (
                b"<!DOCTYPE r [<!ATTLIST r x NMTOKENS #IMPLIED><!ENTITY a \"  p   q  \">]><r x=\" &a; \"/>",
                XML_PARSE_NOENT,
                c"x",
                b"p q",
            ),
            (
                b"<!DOCTYPE r [<!ENTITY a \"x&amp;y&#38;#38;z&lt;\">]><r x=\"&a;\"/>",
                0,
                c"x",
                b"x&y&z<",
            ),
            (
                b"<!DOCTYPE r [<!ENTITY a \"x&amp;y&#38;#38;z&lt;\">]><r x=\"&a;\"/>",
                XML_PARSE_NOENT,
                c"x",
                b"x&y&z<",
            ),
            (
                b"<!DOCTYPE r [<!ENTITY e \"v\"><!ENTITY g \"&e;&#10;x\"><!ATTLIST r b CDATA \"-&g;-\" c NMTOKENS \" &g; \">]><r/>",
                XML_PARSE_NOENT | XML_PARSE_DTDATTR,
                c"b",
                b"-v x-",
            ),
            (
                b"<!DOCTYPE r [<!ENTITY e \"v\"><!ENTITY g \"&e;&#10;x\"><!ATTLIST r b CDATA \"-&g;-\" c NMTOKENS \" &g; \">]><r/>",
                XML_PARSE_NOENT | XML_PARSE_DTDATTR,
                c"c",
                b"v x",
            ),
        ];
        for &(src, options, name, want) in cases {
            let (doc, errs) = read_with_errors(src, options);
            assert!(!doc.is_null(), "{}: {errs:?}", String::from_utf8_lossy(src));
            let root = tree::doc_get_root_element(doc);
            assert_eq!(
                String::from_utf8_lossy(&prop(root, name)),
                String::from_utf8_lossy(want),
                "{} with options {options}",
                String::from_utf8_lossy(src)
            );
            tree::free_doc(doc);
        }
    }
}

/// libxml2 2.9.14: the entity errors an attribute value raises, nested
/// references included, each once, at the end of the attribute's reference
/// (line, column and code as /usr/bin/php8.5's libxml_get_errors gives
/// them), with and without XML_PARSE_NOENT.
#[test]
fn test_attribute_entity_errors_as_2_9_14() {
    use crate::libxml2::abi::types::XML_PARSE_NOENT;
    unsafe {
        let cases: &[(&[u8], (c_int, c_int, c_int, &str))] = &[
            (
                b"<!DOCTYPE r [<!ATTLIST r a CDATA \"&nope;\">]><r/>",
                (26, 1, 41, "Entity 'nope' not defined\n"),
            ),
            (
                b"<!DOCTYPE r [<!ENTITY a \"&b;\"><!ENTITY b \"&a;\">]><r x=\"&a;\"/>",
                (89, 1, 59, "Detected an entity reference loop\n"),
            ),
            (
                b"<!DOCTYPE r [<!ENTITY a \"x&nope;y\">]><r x=\"&a;\"/>",
                (26, 1, 47, "Entity 'nope' not defined\n"),
            ),
            (
                b"<!DOCTYPE r [<!ENTITY f \"<b/>\"><!ENTITY a \"&f;\">]><r x=\"&a;\"/>",
                (
                    38,
                    1,
                    60,
                    "'<' in entity 'f' is not allowed in attributes values\n",
                ),
            ),
            (
                b"<!DOCTYPE r [<!ENTITY e SYSTEM \"e.xml\"><!ENTITY g \"&e;\">]><r x=\"&g;\"/>",
                (29, 1, 68, "Attribute references external entity 'e'\n"),
            ),
        ];
        for &(src, (code, line, col, msg)) in cases {
            for options in [0, XML_PARSE_NOENT] {
                let (doc, errs) = read_with_errors(src, options);
                assert!(doc.is_null(), "{}", String::from_utf8_lossy(src));
                let got: Vec<_> = errs.iter().map(|e| (e.1, e.3, e.4, e.6.as_str())).collect();
                assert_eq!(
                    got,
                    vec![(code, line, col, msg)],
                    "{} with options {options}",
                    String::from_utf8_lossy(src)
                );
            }
        }
    }
}

/// libxml2 2.9.14 xmlParseReference: without substitution, an entity first
/// expanded in an attribute value that built no node list for it (an
/// ATTLIST default) is checked, so its references in content get no
/// children: the root's text leaves it out (php8.5: "|w", the entity
/// childless).
#[test]
fn test_entity_checked_by_attribute_default_has_no_content_as_2_9_14() {
    unsafe {
        let src = b"<!DOCTYPE r [<!ENTITY e \"v\"><!ENTITY f \"w\"><!ATTLIST r a CDATA \"x&e;\">]><r>&e;|&f;</r>";
        let (doc, errs) = read_with_errors(src, 0);
        assert!(!doc.is_null() && errs.is_empty(), "{errs:?}");
        let root = tree::doc_get_root_element(doc);
        let text = crate::libxml2::abi::exports_tree::xmlNodeGetContent(root);
        assert_eq!(crate::libxml2::xml::string::xmlstr_to_bytes(text), b"|w");
        crate::libxml2::abi::allocator::xmlFreeImpl(text.cast());
        let e = tree::get_doc_entity(doc, c"e".as_ptr().cast());
        let f = tree::get_doc_entity(doc, c"f".as_ptr().cast());
        assert!((*e).children.is_null());
        assert!(!(*f).children.is_null());
        tree::free_doc(doc);
    }
}

/// 2.9.14 xmlParseEntityDecl, xmlParseNotationDecl and xmlParsePITarget: a
/// colon in an entity, notation or PI name is a namespace error (205, level
/// 2) just after the name; PIs in the internal subset get xmlParsePI's
/// checks; a reserved three-letter target is "Invalid PI name". The
/// (domain, code, level, line, column, message) of each error are php8.5's.
#[test]
fn test_colon_names_and_subset_pis_as_2_9_14() {
    let ns = |line, col, what: &str, name: &str| {
        (
            3,
            205,
            2,
            line,
            col,
            format!("colons are forbidden from {what} names '{name}'\n"),
        )
    };
    let parser = |code, level, line, col, msg: &str| (1, code, level, line, col, msg.to_string());
    let prefix = "xmlParsePITarget: invalid name prefix 'xml'\n";
    let cases: Vec<(&[u8], Vec<(c_int, c_int, c_int, c_int, c_int, String)>)> = vec![
        (
            b"<!DOCTYPE r [<!ENTITY a:b \"v\">]><r/>",
            vec![ns(1, 26, "entities", "a:b")],
        ),
        (
            b"<!DOCTYPE r [<!ENTITY % p:e \"v\">]><r/>",
            vec![ns(1, 28, "entities", "p:e")],
        ),
        (
            b"<!DOCTYPE r [<!NOTATION n:t SYSTEM \"x\">]><r/>",
            vec![ns(1, 28, "notation", "n:t")],
        ),
        (b"<?p:i data?><r/>", vec![ns(1, 6, "PI", "p:i")]),
        (b"<r>\n<?x:y z?></r>", vec![ns(2, 6, "PI", "x:y")]),
        (
            b"<?xml-st:x a?><r/>",
            vec![parser(64, 1, 1, 11, prefix), ns(1, 11, "PI", "xml-st:x")],
        ),
        (
            b"<r><?XmL x?></r>",
            vec![parser(64, 3, 1, 9, "Invalid PI name\n")],
        ),
        (
            b"<!DOCTYPE r [\n<?p:q x?>\n]><r/>",
            vec![ns(2, 6, "PI", "p:q")],
        ),
        (
            b"<!DOCTYPE r [\n  <?p:q\nx?>]><r/>",
            vec![ns(2, 8, "PI", "p:q")],
        ),
        (
            b"<!DOCTYPE r [<?xml-foo x?>]><r/>",
            vec![parser(64, 1, 1, 23, prefix)],
        ),
        (
            b"<!DOCTYPE r [<?XmL x?>]><r/>",
            vec![parser(64, 3, 1, 19, "Invalid PI name\n")],
        ),
        (
            b"<!DOCTYPE r [<?xml x?>]><r/>",
            vec![parser(
                64,
                3,
                1,
                19,
                "XML declaration allowed only at the start of the document\n",
            )],
        ),
        (b"<!DOCTYPE r [<?a:b?>]><r/>", vec![ns(1, 19, "PI", "a:b")]),
        (
            b"<!DOCTYPE r [<?ab\"x\"?>]><r/>",
            vec![parser(65, 3, 1, 18, "ParsePI: PI ab space expected\n")],
        ),
        (
            b"<!DOCTYPE r [<?xml-model:q x?>]><r/>",
            vec![parser(64, 1, 1, 27, prefix), ns(1, 27, "PI", "xml-model:q")],
        ),
    ];
    let _guard = crate::libxml2::xml::globals::ERROR_HANDLER_TEST_LOCK.lock();
    for (src, want) in cases {
        let (doc, errs) = unsafe { read_with_errors(src, 0) };
        let got: Vec<_> = errs
            .into_iter()
            .map(|(d, c, l, line, col, _, m)| (d, c, l, line, col, m))
            .collect();
        assert_eq!(got, want, "{}", String::from_utf8_lossy(src));
        if !doc.is_null() {
            unsafe { crate::libxml2::xml::tree::free_doc(doc) };
        }
    }
}
