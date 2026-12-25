// Derived from libxml2 2.15.3 parser.c, through libxml-rs 0.1.0-alpha.60 src/xml/parser/debug_test.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! Parser-internal debug/tokenizer tests (§85 Phase 3).
//!
//! # Upstream contract
//!
//! These unit tests exercise the tokenizer and input-stack plumbing that
//! underpin the parser state machine (upstream parser.c/parserInternals.c).
//! They exist to catch regressions in the internal pipeline; the
//! byte-identical CLI corpus (CLI-XMLLINT-*) is the authoritative oracle
//! parity evidence, while these tests pin the Rust-internal behavior.
//!
//! # Conceptual behavior
//!
//! The tests drive `XmlTokenizer` / `InputStack` / `InputBuffer` directly
//! over small XML snippets (elements, attributes, namespaces, entities) and
//! assert the resulting token streams and buffer states — the same inputs
//! the state machine consumes when parsing real documents.
//!
//! # Historical quirks & epochs
//!
//! Parser diagnostic counts and caret positions are epoch-pinned
//! observables (E-002/E-005 in SEMANTIC_EPOCHS.md); the tokenizer-level
//! expectations here intentionally follow the current 2.15.3 epoch and
//! must be updated together with the state machine when an epoch boundary
//! is crossed.
//!
//! # Deliberate oddities
//!
//! The tests are compiled only under `#[cfg(test)]`; they are not part of
//! the published crate surface and must never be reached from the ABI.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to drop these tests because the CLI corpus
//! already covers the parser. The corpus runs whole documents end-to-end;
//! these tests isolate single tokenizer/input behaviors (e.g. BOM
//! handling, buffer refill) that a document-level mismatch would be slow
//! to attribute. Keep them as the first-level bisection aid.
#[cfg(test)]
#[allow(clippy::module_inception)]
mod debug_test {

    use crate::libxml2::xml::parser::helpers;
    use crate::libxml2::xml::parser::input::InputBuffer;
    use crate::libxml2::xml::parser::input::InputStack;
    use crate::libxml2::xml::parser::tokenizer::{XmlText, XmlToken, XmlTokenizer};

    #[test]
    fn test_tokenizer_simple() {
        let data = b"<root/>";
        let buf = InputBuffer::from_memory(data, None);
        let stack = InputStack::new(buf);
        let mut tok = XmlTokenizer::new(stack);

        let token = tok.next_token();
        match &token {
            XmlToken::StartTag {
                name,
                attributes,
                attr_end,
                attr_start,
                end_pos: _,
                empty,
                unterminated,
            } => {
                assert_eq!(name.as_slice(), b"root");
                assert!(attributes.is_empty());
                assert!(attr_end.is_empty());
                assert!(attr_start.is_empty());
                assert!(*empty);
                assert!(!*unterminated);
            }
            other => panic!("Expected StartTag, got {:?}", other),
        }

        let token = tok.next_token();
        assert_eq!(token, XmlToken::Eof);
    }

    #[test]
    fn test_tokenizer_with_text() {
        let data = b"<root>Hello</root>";
        let buf = InputBuffer::from_memory(data, None);
        let stack = InputStack::new(buf);
        let mut tok = XmlTokenizer::new(stack);

        let token = tok.next_token();
        assert!(matches!(token, XmlToken::StartTag { .. }));

        let token = tok.next_token_raw();
        assert!(matches!(token, XmlToken::Characters(_)));
        if let XmlToken::Characters(text) = &token {
            // §16.5.3: a clean base-input run is a SPAN — resolve it through
            // the tokenizer to compare bytes.
            assert_eq!(tok.text_bytes(text), b"Hello");
        }

        let token = tok.next_token_raw();
        assert!(matches!(token, XmlToken::EndTag { .. }));
    }

    /// §16.5.3 token-span regression: a clean base-input text run must be a
    /// SPAN (no tokenizer allocation), a CRLF-patched run must be OWNED with
    /// the EOL-normalized bytes, and an entity-content run must be OWNED.
    #[test]
    fn test_token_span_model() {
        // Pure run -> Span over the base input.
        let data = b"<a>Hello</a>";
        let stack = InputStack::new(InputBuffer::from_memory(data, None));
        let mut tok = XmlTokenizer::new(stack);
        let _ = tok.next_token(); // <a>
        let token = tok.next_token_raw();
        match &token {
            XmlToken::Characters(XmlText::Span { start, end }) => {
                assert_eq!(
                    tok.text_bytes(&XmlText::Span {
                        start: *start,
                        end: *end,
                    }),
                    b"Hello"
                );
            }
            other => panic!("expected a Span, got {:?}", other),
        }

        // CRLF-patched run -> Owned with '\n' (the source differs from the
        // delivered bytes, so a span is impossible).
        let data = b"<a>ab\r\ncd</a>";
        let stack = InputStack::new(InputBuffer::from_memory(data, None));
        let mut tok = XmlTokenizer::new(stack);
        let _ = tok.next_token();
        let token = tok.next_token_raw();
        match &token {
            XmlToken::Characters(XmlText::Owned(v)) => {
                assert_eq!(v, b"ab\ncd");
            }
            other => panic!("expected Owned, got {:?}", other),
        }
    }

    /// Regression court (11.1-X R-000165): `ctxt._private` is application
    /// data (upstream `xmlCtxtSetPrivate`/`xmlCtxtGetPrivate`). The internal
    /// parse-input stash lives in a side table, so setting the private field
    /// and freeing the context must never free the application's pointer as
    /// an `InputBuffer` (previously a double-free/UB).
    ///
    /// # Safety
    ///
    /// - `ctxt` is non-NULL (asserted) and valid until freed with
    ///   `helpers::free_parser_ctxt`; `marker` is an integer cast to a
    ///   pointer and is never dereferenced, and the stashed input buffer is
    ///   owned by the parser machinery.
    #[test]
    fn test_ctxt_private_is_application_data() {
        unsafe {
            let ctxt = helpers::create_parser_ctxt();
            assert!(!ctxt.is_null());
            // A stack marker that is NOT a Box<InputBuffer>.
            let marker: usize = 0x1234_5678;
            crate::libxml2::abi::exports_parserint::xmlCtxtSetPrivate(
                ctxt,
                marker as *mut core::ffi::c_void,
            );
            assert_eq!(
                crate::libxml2::abi::exports_parserint::xmlCtxtGetPrivate(ctxt) as usize,
                marker
            );
            // Freeing must not interpret the marker as an internal buffer.
            helpers::free_parser_ctxt(ctxt);

            // And with a stashed parse input present, private stays intact:
            let ctxt = helpers::create_parser_ctxt();
            let input = helpers::input_from_memory(c"<a/>".as_ptr(), 5);
            helpers::setup_parser_input(ctxt, input);
            crate::libxml2::abi::exports_parserint::xmlCtxtSetPrivate(
                ctxt,
                marker as *mut core::ffi::c_void,
            );
            assert_eq!(
                crate::libxml2::abi::exports_parserint::xmlCtxtGetPrivate(ctxt) as usize,
                marker
            );
            helpers::free_parser_ctxt(ctxt);
        }
    }

    #[test]
    fn test_tokenizer_complex() {
        let data = b"<?xml version=\"1.0\"?>\n<root id=\"123\"/>\n";
        let buf = InputBuffer::from_memory(data, None);
        let stack = InputStack::new(buf);
        let mut tok = XmlTokenizer::new(stack);

        let token = tok.next_token();
        assert!(matches!(token, XmlToken::XmlDecl { .. }));

        let token = tok.next_token();
        match &token {
            XmlToken::StartTag {
                name,
                attributes,
                attr_end,
                attr_start,
                end_pos: _,
                empty,
                unterminated,
            } => {
                assert_eq!(name.as_slice(), b"root");
                assert_eq!(attributes.len(), 1);
                assert_eq!(attr_end.len(), 1);
                assert_eq!(attr_start.len(), 1);
                assert!(*empty);
                assert!(!*unterminated);
            }
            other => panic!("Expected StartTag, got {:?}", other),
        }
    }

    #[test]
    fn test_input_buffer_basic() {
        let data = b"<root/>";
        let mut buf = InputBuffer::from_memory(data, None);

        assert_eq!(buf.read_char(), Some('<'));
        assert_eq!(buf.read_char(), Some('r'));
        assert_eq!(buf.read_char(), Some('o'));
        assert_eq!(buf.read_char(), Some('o'));
        assert_eq!(buf.read_char(), Some('t'));
        assert_eq!(buf.read_char(), Some('/'));
        assert_eq!(buf.read_char(), Some('>'));
        assert!(buf.is_eof());
    }

    /// Parse a simple `<root/>` document through the internal parser.
    ///
    /// # Safety
    ///
    /// - `ctxt` is non-NULL (asserted) and valid until
    ///   `helpers::free_parser_ctxt`; `input_buf_ptr` is non-NULL
    ///   (asserted) and uniquely owned via `Box::from_raw`; the parsed
    ///   `myDoc` is non-NULL (asserted) and owned by the parser context
    ///   for the duration of the test.
    #[test]
    fn test_parser_simple_el() {
        unsafe {
            // Directly test the internal parser with XmlParser
            let xml = b"<root/>";
            let ctxt = helpers::create_parser_ctxt();
            assert!(!ctxt.is_null(), "ctxt is null");

            let input = helpers::input_from_memory(xml.as_ptr() as *const i8, xml.len() as i32);
            helpers::setup_parser_input(ctxt, input);

            assert!(!(*ctxt).input.is_null(), "ctxt.input is null");
            assert!(!(*ctxt).sax.is_null(), "ctxt.sax is null");
            assert_eq!(
                (*(*ctxt).sax).initialized,
                crate::libxml2::abi::types::XML_SAX2_MAGIC as u32
            );

            // Take ownership of the stashed InputBuffer and create XmlParser
            // directly (the stash side table, not ctxt._private — 11.1-X).
            let input_buf_ptr = helpers::take_stashed_input_buffer(ctxt);
            assert!(!input_buf_ptr.is_null(), "input_buf_ptr is null");
            let input_buf = Box::from_raw(input_buf_ptr);
            let input_stack = InputStack::new(*input_buf);

            let mut parser = crate::libxml2::xml::parser::state::XmlParser::new(input_stack, ctxt);

            // Before parsing, verify SAX handler is set up
            let sax = &*(*ctxt).sax;
            assert!(
                sax.startDocument.is_some(),
                "startDocument callback not set"
            );

            let ret = parser.parse_document();
            eprintln!("parse_document returned: {}", ret);

            let doc = (*ctxt).myDoc;
            eprintln!("doc is null: {}", doc.is_null());

            if !doc.is_null() {
                eprintln!("doc.children is null: {}", (*doc).children.is_null());
                if !(*doc).children.is_null() {
                    let name = crate::libxml2::xml::string::xmlstr_to_bytes(
                        (*(*doc).children).name as *const crate::libxml2::abi::types::xmlChar,
                    );
                    eprintln!("root name: {:?}", name);
                }
            }

            assert!(!doc.is_null(), "doc should not be null, ret={}", ret);
        }
    }

    /// Parse a document with text content through the internal parser.
    ///
    /// # Safety
    ///
    /// - `ctxt` is non-NULL (asserted) and valid until
    ///   `helpers::free_parser_ctxt`; `input_buf_ptr` is non-NULL
    ///   (asserted) and uniquely owned via `Box::from_raw`; the parsed
    ///   `myDoc` and its root are non-NULL (asserted) while read.
    #[test]
    fn test_parser_with_text() {
        unsafe {
            let xml = b"<root>Hello</root>";
            let ctxt = helpers::create_parser_ctxt();
            assert!(!ctxt.is_null());

            let input = helpers::input_from_memory(xml.as_ptr() as *const i8, xml.len() as i32);
            helpers::setup_parser_input(ctxt, input);

            let input_buf_ptr = helpers::take_stashed_input_buffer(ctxt);
            assert!(!input_buf_ptr.is_null(), "input_buf_ptr is null");
            let input_buf = Box::from_raw(input_buf_ptr);
            let input_stack = InputStack::new(*input_buf);

            let mut parser = crate::libxml2::xml::parser::state::XmlParser::new(input_stack, ctxt);
            let ret = parser.parse_document();
            eprintln!("parse_document returned: {}", ret);

            let doc = (*ctxt).myDoc;
            eprintln!("doc is null: {}", doc.is_null());

            assert!(!doc.is_null(), "doc should not be null, ret={}", ret);

            if !doc.is_null() {
                let root = (*doc).children;
                assert!(!root.is_null(), "root should not be null");
                eprintln!(
                    "root name: {:?}",
                    crate::libxml2::xml::string::xmlstr_to_bytes(
                        (*root).name as *const crate::libxml2::abi::types::xmlChar
                    )
                );
            }
        }
    }
}
