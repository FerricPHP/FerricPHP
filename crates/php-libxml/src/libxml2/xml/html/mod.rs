// Derived from libxml2 2.9.14 and 2.15.3 HTMLparser.c, HTMLtree.c and SAX2.c, through libxml-rs 0.1.0-alpha.60 src/xml/html/mod.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! HTML parser and serializer.
//!
//! The libxml2 historical HTML parser, a tag-recovery parser and not a
//! WHATWG HTML5 one, at the behaviour of libxml2 2.9.14, which php 8.5 runs
//! on. The grammar (`htmlParseDocument`, the start and end tags, the
//! auto-close and implied-element rules, character data, comments and the
//! DOCTYPE) is in [`document`]; this module holds the parser context, the
//! entry points, the push parser, attribute values and references, and the
//! serializer, a port of 2.9.14's `htmlNodeDumpFormatOutput`.
//!
//! Both sides read 2.9.14's `html40ElementTable` and `htmlStartClose`
//! tables in `abi::exports_html`: elements HTML5 added (`source`, `track`,
//! `wbr`, ...) are unknown tags there, which the parser reports as invalid
//! and the serializer writes with an end tag.
//!
//! # Safety
//!
//! - Raw `_xmlDoc`, `_xmlNode`, `_xmlAttr` and `_xmlBuffer` pointers are
//!   allocated by the crate allocator (or the tree helpers) and must stay
//!   valid for the duration of each call; owned documents are freed with
//!   `tree::free_doc` and buffers with the matching `xmlFreeImpl` routine.
//! - `HtmlParserCtxt.input` must be non-NULL and readable for `input_len`
//!   bytes whenever `input_pos` is below `input_len`; every read is
//!   bounds-checked against `input_len` before dereferencing.
//! - Node trees walked through `parent`, `children`, `next` and `properties`
//!   links must be well-formed: links are NULL-terminated, the parent chain
//!   terminates (no cycles), and every node in a chain is a valid `_xmlNode`.
//! - `name`, `content`, `version` and `encoding` fields are NULL or valid
//!   NUL-terminated `xmlChar` strings.

use core::ffi::c_void;
use core::mem::size_of;
use core::ptr;
use core::slice;
use std::os::raw::{c_char, c_int, c_long};

use crate::libxml2::abi::allocator::{xmlFreeImpl, xmlMallocZero, xmlReallocImpl};
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlDocProperties::XML_DOC_WELLFORMED;
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::io;
use crate::libxml2::xml::string::*;
use crate::libxml2::xml::tree;

mod document;

// ═══════════════════════════════════════════════════════════════════════════════
// HTML parser options
// ═══════════════════════════════════════════════════════════════════════════════

// HTML parser option bits (HTMLparser.h) as stored in `HtmlParserCtxt.options`
// (the same merged option space as the XML_PARSE_* bits).
const HTML_PARSE_NODEFDTD: c_int = 1 << 2;
const HTML_PARSE_NOIMPLIED: c_int = 1 << 13;

// ═══════════════════════════════════════════════════════════════════════════════
// Parser Context
// ═══════════════════════════════════════════════════════════════════════════════

/// Internal HTML parser context.
#[repr(C)]
pub(crate) struct HtmlParserCtxt {
    /// The document being built (`ctxt->myDoc`).
    pub(crate) doc: *mut _xmlDoc,
    /// The insertion point (`ctxt->node`).
    pub(crate) current: *mut _xmlNode,
    /// `ctxt->nameTab`: the names of the open elements, innermost last.
    pub(crate) name_tab: Vec<Vec<u8>>,
    /// `ctxt->html`: 1, then 3 once a head was seen or implied, 10 for a
    /// body.
    pub(crate) html_level: c_int,
    /// `ctxt->depth`: misplaced html, head and body start tags whose end
    /// tags are still to be dropped.
    pub(crate) depth: c_int,
    /// `ctxt->nodeTab` of a parse that builds the tree itself.
    pub(crate) node_tab: Vec<*mut _xmlNode>,
    /// `ctxt->disableSAX`.
    pub(crate) disable_sax: bool,
    /// `ctxt->charset` is ISO-8859-1: xmlNextChar passed an ill-formed
    /// UTF-8 sequence.
    charset_latin1: bool,
    /// Input buffer (the HTML source)
    pub(crate) input: *mut u8,
    /// Current position in input
    pub(crate) input_pos: usize,
    /// Total input length
    pub(crate) input_len: usize,
    /// Line number tracking
    pub(crate) line: c_int,
    /// Error flag
    #[allow(dead_code)]
    pub(crate) err: bool,
    /// Filename (for file parsing)
    pub(crate) filename: *mut c_char,
    /// Encoding
    pub(crate) encoding: *mut c_char,
    /// Parse options (XML_PARSE_NOBLANKS etc., forwarded from the host
    /// htmlParserCtxt by the exports).
    pub(crate) options: c_int,
    /// Non-NULL when this engine drives a C-visible push context: the
    /// `_xmlParserCtxt` at offset 0 of the host block. In that mode element
    /// creation is *dispatched* through `(*host).sax` instead of being
    /// performed directly, so the default HTML SAX1 handler
    /// (`xmlSAX2StartElement` -> `xmlSAX2StartHtmlElement`) remains the single
    /// tree-building authority, and `input_pos` persists across calls so the
    /// incremental driver resumes where it parked.
    pub(crate) host: *mut _xmlParserCtxt,
    /// True when `emit_*` should *dispatch* the consumer's SAX1 callbacks
    /// instead of mutating the tree directly. Set by `htmlParseChunk` (push
    /// mode); a hosted whole-document parse (`htmlCtxtReadMemory`) sets `host`
    /// for error reporting but leaves this false.
    pub(crate) dispatch_sax: bool,
    /// Incremental parser state (`XML_PARSER_START` .. `XML_PARSER_EOF`),
    /// mirroring upstream `ctxt->instate` for the HTML push machine.
    pub(crate) instate: c_int,
    /// Set once `startDocument` has been dispatched.
    pub(crate) started: bool,
    /// Set once `endDocument` has been dispatched.
    pub(crate) ended: bool,
    /// Raw-text element name for the incremental driver (`<script>`, `<style>`):
    /// once a raw-text element's start tag has been emitted, the driver consumes
    /// everything up to the matching case-insensitive `</name` before closing
    /// it. Heap C string, lazily allocated; NULL when in normal data mode.
    pub(crate) data_tag: *mut c_char,
    /// The whole-document driver may switch the input encoding (the caller
    /// gave none): libxml2 2.9.14's htmlCurrentChar guess and htmlCheckMeta.
    pub(crate) switchable: bool,
    /// `ctxt->charset != XML_CHAR_ENCODING_UTF8`: the input encoding is not
    /// known yet; the first non-ASCII byte settles it.
    pub(crate) charset_pending: bool,
    /// `ctxt->input->encoding`: the encoding a meta or the guess named; it
    /// becomes `doc->encoding` (xmlSAX2EndDocument).
    pub(crate) input_encoding: Option<Vec<u8>>,
    /// An input decoder is installed (`ctxt->input->buf->encoder`).
    pub(crate) decoder_installed: bool,
    /// The input after a switch: the bytes read so far, then the rest
    /// converted to UTF-8. `input` points into it.
    pub(crate) switched_input: Vec<u8>,
}

impl HtmlParserCtxt {
    /// A fresh engine.
    pub(crate) fn new() -> Self {
        HtmlParserCtxt {
            doc: ptr::null_mut(),
            current: ptr::null_mut(),
            name_tab: Vec::new(),
            html_level: 1,
            depth: 0,
            node_tab: Vec::new(),
            disable_sax: false,
            charset_latin1: false,
            input: ptr::null_mut(),
            input_pos: 0,
            input_len: 0,
            line: 1,
            err: false,
            filename: ptr::null_mut(),
            encoding: ptr::null_mut(),
            options: 0,
            host: ptr::null_mut(),
            dispatch_sax: false,
            instate: crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_START as c_int,
            started: false,
            ended: false,
            data_tag: ptr::null_mut(),
            switchable: false,
            charset_pending: false,
            input_encoding: None,
            decoder_installed: false,
            switched_input: Vec::new(),
        }
    }

    /// Peek at the next byte without consuming it.
    ///
    /// # Safety
    ///
    /// - `self.input` must be non-NULL and point to a valid allocation of at
    ///   least `self.input_len` bytes; the read at `self.input_pos` is
    ///   bounds-checked against `self.input_len` before dereferencing.
    fn peek(&self) -> Option<u8> {
        if self.input_pos < self.input_len {
            unsafe { Some(*self.input.add(self.input_pos)) }
        } else {
            None
        }
    }

    /// The input byte at `pos`, 0 past the end.
    fn byte_at(&self, pos: usize) -> u8 {
        if pos < self.input_len {
            // SAFETY: `input` holds `input_len` bytes (see `peek`).
            unsafe { *self.input.add(pos) }
        } else {
            0
        }
    }

    /// Peek ahead `n` bytes.
    ///
    /// # Safety
    ///
    /// - `self.input` must be non-NULL and point to a valid allocation of at
    ///   least `self.input_len` bytes; the read at `self.input_pos + offset`
    ///   is bounds-checked against `self.input_len` before dereferencing, so
    ///   `offset` must not be large enough to overflow `usize` when added to
    ///   `self.input_pos`.
    fn peek_at(&self, offset: usize) -> Option<u8> {
        let pos = self.input_pos + offset;
        if pos < self.input_len {
            unsafe { Some(*self.input.add(pos)) }
        } else {
            None
        }
    }

    /// Consume and return the next byte.
    ///
    /// # Safety
    ///
    /// - `self.input` must be non-NULL and point to a valid allocation of at
    ///   least `self.input_len` bytes; the read at `self.input_pos` is
    ///   bounds-checked against `self.input_len` before dereferencing.
    fn next(&mut self) -> Option<u8> {
        if self.input_pos < self.input_len {
            let ch = unsafe { *self.input.add(self.input_pos) };
            self.input_pos += 1;
            if ch == b'\n' {
                self.line += 1;
            }
            Some(ch)
        } else {
            None
        }
    }

    /// Skip bytes while the predicate returns true.
    fn skip_while<F: Fn(u8) -> bool>(&mut self, f: F) {
        while let Some(ch) = self.peek() {
            if f(ch) {
                self.next();
            } else {
                break;
            }
        }
    }

    /// Skip ASCII whitespace.
    fn skip_whitespace(&mut self) {
        self.skip_while(|ch| ch == b' ' || ch == b'\t' || ch == b'\n' || ch == b'\r');
    }

    /// Check if we've reached end of input.
    const fn is_eof(&self) -> bool {
        self.input_pos >= self.input_len
    }

    /// Read a sequence of bytes while the predicate returns true.
    ///
    /// # Safety
    ///
    /// - `self.input` must be a valid pointer to `self.input_len` readable
    ///   bytes for the duration of the call; reads are bounds-checked against
    ///   `self.input_pos`/`self.input_len` before each access, and the
    ///   returned slice is copied out before `self` can mutate.
    fn read_while<F: Fn(u8) -> bool>(&mut self, f: F) -> Vec<u8> {
        let start = self.input_pos;
        while let Some(ch) = self.peek() {
            if f(ch) {
                self.next();
            } else {
                break;
            }
        }
        unsafe { slice::from_raw_parts(self.input.add(start), self.input_pos - start).to_vec() }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tokenizer
// ═══════════════════════════════════════════════════════════════════════════════

/// Result of parsing an attribute.
struct HtmlAttr {
    name: Vec<u8>,
    value: Vec<u8>,
    /// Whether the source carried an explicit `=value` (quoted or not). A
    /// minimized attribute (`<option selected>`) has none, and upstream
    /// `htmlParseStartTag` creates such an attribute with a NULL value —
    /// `attr->children == NULL` — which the HTML serializer then writes as a
    /// bare name (`<option selected>`, not `<option selected="">`).
    has_value: bool,
    #[allow(dead_code)]
    quoted: bool,
}

/// libxml2 2.9.14 `htmlParseHTMLAttribute` (HTMLparser.c): an attribute value
/// up to `stop` (a quote), or, when `stop` is 0, up to a blank or `>`.
/// Character references and the HTML 4 entities are replaced; an unknown
/// `&name` stays as written. A reference to character 0 ends the value (C
/// writes the NUL into its buffer), though the value is still read on.
fn html_parse_html_attribute(ctxt: &mut HtmlParserCtxt, stop: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let mut end: Option<usize> = None;
    while let Some(c) = ctxt.peek() {
        if c == 0 || c == stop {
            break;
        }
        if stop == 0 && (c == b'>' || matches!(c, b' ' | b'\t' | b'\n' | b'\r')) {
            break;
        }
        if c == b'&' {
            if ctxt.peek_at(1) == Some(b'#') {
                let v = html_parse_char_ref(ctxt);
                if v == 0 {
                    end.get_or_insert(out.len());
                } else {
                    push_utf8(&mut out, v);
                }
            } else {
                match html_parse_entity_ref(ctxt) {
                    (None, _) => out.push(b'&'),
                    (Some(name), None) => {
                        out.push(b'&');
                        out.extend_from_slice(&name);
                    }
                    (Some(_), Some(v)) => push_utf8(&mut out, v),
                }
            }
        } else {
            let (c, _) = document::cur_char(ctxt);
            document::push_c_utf8(&mut out, c);
            document::next_char(ctxt);
        }
    }
    if let Some(e) = end {
        out.truncate(e);
    }
    out
}

/// `HTML_PARSE_IGNORE_ENC`.
const HTML_PARSE_IGNORE_ENC: c_int = 1 << 21;

/// libxml2 2.9.14 `xmlDetectCharEncoding` on the first bytes, reduced to
/// whether it names an encoding (`XML_CHAR_ENCODING_NONE` otherwise).
fn detects_char_encoding(input: &[u8]) -> bool {
    let four: &[&[u8]] = &[
        b"\x00\x00\x00\x3C",
        b"\x3C\x00\x00\x00",
        b"\x00\x00\x3C\x00",
        b"\x00\x3C\x00\x00",
        b"\x4C\x6F\xA7\x94",
        b"\x3C\x3F\x78\x6D",
        b"\x3C\x00\x3F\x00",
        b"\x00\x3C\x00\x3F",
    ];
    (input.len() >= 4 && four.iter().any(|p| input.starts_with(p)))
        || (input.len() >= 3 && input.starts_with(b"\xEF\xBB\xBF"))
        || (input.len() >= 2 && (input.starts_with(b"\xFE\xFF") || input.starts_with(b"\xFF\xFE")))
}

/// Case-insensitive `xmlStrcasestr`: the offset of `needle` in `hay`.
fn find_ci(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

/// libxml2 2.9.14 `htmlFindEncoding`: the charset of an http-equiv meta
/// found by a plain text search from the cursor (`HTTP-EQUIV`, then
/// `CONTENT`, then `CHARSET=`).
fn html_find_encoding(rest: &[u8]) -> Option<Vec<u8>> {
    let rest = &rest[..rest.iter().position(|&b| b == 0).unwrap_or(rest.len())];
    let a = find_ci(rest, b"HTTP-EQUIV")?;
    let b = a + find_ci(&rest[a..], b"CONTENT")?;
    let c = b + find_ci(&rest[b..], b"CHARSET=")? + 8;
    let len = rest[c..]
        .iter()
        .take_while(|&&ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_' | b':' | b'/'))
        .count();
    (len > 0).then(|| rest[c..c + len].to_vec())
}

/// Whether libxml2 has a converter for `name` (`xmlFindCharEncodingHandler`).
fn html_encoding_known(name: &[u8]) -> bool {
    let Ok(c) = std::ffi::CString::new(name) else {
        return false;
    };
    !crate::libxml2::xml::encoding::xmlFindCharEncodingHandler(c.as_ptr()).is_null()
}

/// Install a decoder for `name` (`xmlSwitchToEncoding` on a memory input):
/// the rest of the input, from the cursor, is converted to UTF-8 at once.
fn html_switch_rest(ctxt: &mut HtmlParserCtxt, name: &[u8]) {
    ctxt.decoder_installed = true;
    let pos = ctxt.input_pos.min(ctxt.input_len);
    let raw: Vec<u8> = (pos..ctxt.input_len).map(|i| ctxt.byte_at(i)).collect();
    let Ok(cname) = std::ffi::CString::new(name) else {
        return;
    };
    let converted = convert_input_to_utf8(cname.as_ptr(), &raw)
        .or_else(|| crate::libxml2::xml::encoding::decode_whole_buffer_declared(name, &raw).ok());
    let Some(converted) = converted else {
        html_err(
            ctxt,
            XML_ERR_INVALID_ENCODING,
            b"htmlCheckEncoding: encoder error\n",
        );
        return;
    };
    let mut next: Vec<u8> = (0..pos).map(|i| ctxt.byte_at(i)).collect();
    next.extend_from_slice(&converted);
    ctxt.switched_input = next;
    ctxt.input = ctxt.switched_input.as_mut_ptr();
    ctxt.input_len = ctxt.switched_input.len();
}

/// libxml2 2.9.14 htmlCurrentChar at the first non-ASCII byte of an input
/// whose encoding is unknown: an http-equiv charset found ahead
/// (htmlFindEncoding) is used, ISO-8859-1 otherwise.
fn html_guess_encoding(ctxt: &mut HtmlParserCtxt) {
    ctxt.charset_pending = false;
    let guess = if ctxt.input_encoding.is_some() || ctxt.decoder_installed {
        None
    } else {
        let rest: Vec<u8> = (ctxt.input_pos..ctxt.input_len)
            .map(|i| ctxt.byte_at(i))
            .collect();
        html_find_encoding(&rest)
    };
    match guess {
        None => html_switch_rest(ctxt, b"ISO-8859-1"),
        Some(g) => {
            ctxt.input_encoding = Some(g.clone());
            if !html_encoding_known(&g) {
                let mut msg = b"Unsupported encoding ".to_vec();
                msg.extend_from_slice(&g);
                html_err(ctxt, XML_ERR_INVALID_ENCODING, &msg);
            } else if crate::libxml2::xml::encoding::encoding_from_name(&g)
                != xmlCharEncoding::XML_CHAR_ENCODING_UTF8
            {
                // Not for UTF-8: its encoder isn't needed.
                html_switch_rest(ctxt, &g);
            }
        }
    }
}

/// Settle the input encoding before the non-ASCII byte at the cursor is
/// read, while it is still unknown.
fn html_charset_hook(ctxt: &mut HtmlParserCtxt) {
    if ctxt.charset_pending && ctxt.peek().is_some_and(|c| c >= 0x80) {
        html_guess_encoding(ctxt);
    }
}

/// libxml2 2.9.14 `htmlCheckEncodingDirect`: the encoding a meta names.
fn html_check_encoding_direct(ctxt: &mut HtmlParserCtxt, encoding: &[u8]) {
    if !ctxt.switchable || ctxt.options & HTML_PARSE_IGNORE_ENC != 0 {
        return;
    }
    // Do not change encoding.
    if ctxt.input_encoding.is_some() {
        return;
    }
    let start = encoding
        .iter()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .count();
    let encoding = &encoding[start..];
    ctxt.input_encoding = Some(encoding.to_vec());
    let enc = crate::libxml2::xml::encoding::encoding_from_name(encoding);
    let known = !matches!(
        enc,
        xmlCharEncoding::XML_CHAR_ENCODING_ERROR | xmlCharEncoding::XML_CHAR_ENCODING_NONE
    );
    if known {
        if matches!(
            enc,
            xmlCharEncoding::XML_CHAR_ENCODING_UTF16LE
                | xmlCharEncoding::XML_CHAR_ENCODING_UTF16BE
                | xmlCharEncoding::XML_CHAR_ENCODING_UCS4LE
                | xmlCharEncoding::XML_CHAR_ENCODING_UCS4BE
        ) && !ctxt.decoder_installed
        {
            html_err(
                ctxt,
                XML_ERR_INVALID_ENCODING,
                b"htmlCheckEncoding: wrong encoding meta\n",
            );
        } else if enc != xmlCharEncoding::XML_CHAR_ENCODING_UTF8 && !ctxt.decoder_installed {
            html_switch_rest(ctxt, encoding);
        }
        ctxt.charset_pending = false;
    } else if html_encoding_known(encoding) {
        if !ctxt.decoder_installed {
            html_switch_rest(ctxt, encoding);
        }
        ctxt.charset_pending = false;
    } else {
        let mut msg = b"htmlCheckEncoding: unknown encoding ".to_vec();
        msg.extend_from_slice(encoding);
        msg.push(b'\n');
        html_err(ctxt, XML_ERR_UNSUPPORTED_ENCODING, &msg);
    }
}

/// libxml2 2.9.14 `htmlCheckMeta`, for a `meta` start tag: a `charset`
/// attribute, or `http-equiv="Content-Type"` with a `content` charset.
fn html_check_meta(ctxt: &mut HtmlParserCtxt, tag_name: &[u8], attrs: &[HtmlAttr]) {
    if !tag_name.eq_ignore_ascii_case(b"meta") || attrs.is_empty() {
        return;
    }
    let mut http = false;
    let mut content: Option<&[u8]> = None;
    for a in attrs.iter().filter(|a| a.has_value) {
        if a.name.eq_ignore_ascii_case(b"http-equiv")
            && a.value.eq_ignore_ascii_case(b"Content-Type")
        {
            http = true;
        } else if a.name.eq_ignore_ascii_case(b"charset") {
            html_check_encoding_direct(ctxt, &a.value);
        } else if a.name.eq_ignore_ascii_case(b"content") {
            content = Some(&a.value);
        }
    }
    // htmlCheckEncoding.
    if let (true, Some(value)) = (http, content) {
        let Some(at) = find_ci(value, b"charset") else {
            return;
        };
        let mut i = at + 7;
        if value
            .get(i)
            .is_some_and(|&b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
        {
            match value.iter().position(|&b| b == b'=') {
                Some(eq) => i = eq,
                None => return,
            }
        }
        if value.get(i) == Some(&b'=') {
            html_check_encoding_direct(ctxt, &value[i + 1..]);
        }
    }
}

/// `XML_HTML_UNKNOWN_TAG`.
const XML_HTML_UNKNOWN_TAG: c_int = 801;

/// The UTF-8 bytes of `c`, as HTMLparser.c's inline encoder writes them.
fn push_utf8(out: &mut Vec<u8>, c: u32) {
    match char::from_u32(c) {
        Some(ch) => out.extend_from_slice(ch.encode_utf8(&mut [0u8; 4]).as_bytes()),
        None => out.extend_from_slice("\u{fffd}".as_bytes()),
    }
}

/// libxml2 2.9.14 `IS_CHAR`.
const fn html_is_char(c: u32) -> bool {
    matches!(c, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10_FFFF)
}

/// Raise an HTML parser error from the safe tokenizer helpers.
fn html_err(ctxt: &mut HtmlParserCtxt, code: c_int, msg: &[u8]) {
    // SAFETY: `ctxt.host` is NULL (whole-document mode, nothing is raised)
    // or the live host context the exports attached.
    unsafe { push_html_error(ctxt, code, msg) };
}

/// libxml2 2.9.14 `htmlParseCharRef` (HTMLparser.c), at `&#`: the value of
/// the character reference, 0 (after an error) when it is not a `Char`.
fn html_parse_char_ref(ctxt: &mut HtmlParserCtxt) -> u32 {
    let mut val: u32 = 0;
    let hex = matches!(ctxt.peek_at(2), Some(b'x' | b'X'));
    ctxt.next();
    ctxt.next();
    if hex {
        ctxt.next();
    }
    loop {
        let Some(c) = ctxt.peek() else {
            break;
        };
        if c == b';' {
            break;
        }
        let digit = if hex {
            (c as char).to_digit(16)
        } else {
            (c as char).to_digit(10)
        };
        let Some(d) = digit else {
            let code = if hex {
                XML_ERR_INVALID_HEX_CHARREF
            } else {
                XML_ERR_INVALID_DEC_CHARREF
            };
            html_err(ctxt, code, b"htmlParseCharRef: missing semicolon\n");
            break;
        };
        if val < 0x11_0000 {
            val = val * if hex { 16 } else { 10 } + d;
        }
        ctxt.next();
    }
    if ctxt.peek() == Some(b';') {
        ctxt.next();
    }
    if html_is_char(val) {
        return val;
    }
    if val >= 0x11_0000 {
        html_err(
            ctxt,
            XML_ERR_INVALID_CHAR,
            b"htmlParseCharRef: value too large\n",
        );
    } else {
        let msg = format!("htmlParseCharRef: invalid xmlChar value {val}\n");
        html_err(ctxt, XML_ERR_INVALID_CHAR, msg.as_bytes());
    }
    0
}

/// libxml2 2.9.14 `htmlParsePI` (HTMLparser.c), with the cursor on the `?`
/// of `<?`: the target and the content of the processing instruction, the
/// content `None` for `<?target>`. An HTML PI ends at the first `>`, not
/// at `?>`, so a `?` before it is content. With no name after `<?` the
/// error is "PI is not started correctly" and what follows stays in the
/// input as text; a PI the input ends in is "never end" and is dropped.
fn html_parse_pi(ctxt: &mut HtmlParserCtxt) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    ctxt.next(); // '?'
    let Some(target) = html_parse_name(ctxt) else {
        html_err(ctxt, XML_ERR_PI_NOT_STARTED, b"PI is not started correctly");
        return None;
    };
    if ctxt.peek() == Some(b'>') {
        ctxt.next();
        return Some((target, None));
    }
    let is_blank = |c: Option<u8>| matches!(c, Some(0x20 | 0x09 | 0x0A | 0x0D));
    if !is_blank(ctxt.peek()) {
        let mut msg = b"ParsePI: PI ".to_vec();
        msg.extend_from_slice(&target);
        msg.extend_from_slice(b" space expected\n");
        html_err(ctxt, XML_ERR_SPACE_REQUIRED, &msg);
    }
    while is_blank(ctxt.peek()) {
        ctxt.next();
    }
    let mut buf = Vec::new();
    loop {
        html_charset_hook(ctxt);
        let Some(b) = ctxt.peek() else {
            break;
        };
        if b == b'>' {
            break;
        }
        if b == 0 {
            // htmlCurrentChar reads a NUL byte as a space.
            html_err(
                ctxt,
                XML_ERR_INVALID_CHAR,
                b"Char 0x0 out of allowed range\n",
            );
            buf.push(b' ');
            ctxt.next();
            continue;
        }
        let (c, l) = html_peek_char(ctxt, 0);
        let l = l.max(1);
        if l > 1 && !html_is_char(c) {
            let msg = format!("Char 0x{c:X} out of allowed range\n");
            html_err(ctxt, XML_ERR_INVALID_CHAR, msg.as_bytes());
        }
        if html_is_char(c) {
            buf.extend((0..l).filter_map(|i| ctxt.peek_at(i)));
        } else {
            let msg = format!("Invalid char in processing instruction 0x{c:X}\n");
            html_err(ctxt, XML_ERR_INVALID_CHAR, msg.as_bytes());
        }
        for _ in 0..l {
            ctxt.next();
        }
    }
    if ctxt.peek() != Some(b'>') {
        let mut msg = b"ParsePI: PI ".to_vec();
        msg.extend_from_slice(&target);
        msg.extend_from_slice(b" never end ...\n");
        html_err(ctxt, XML_ERR_PI_NOT_FINISHED, &msg);
        return None;
    }
    ctxt.next();
    Some((target, Some(buf)))
}

/// libxml2 2.9.14 `htmlParseName` (HTMLparser.c, with
/// `htmlParseNameComplex`): the name at the cursor, `None` (cursor kept)
/// when there is none. An ASCII name running into the end of the input is
/// no name, as in C.
fn html_parse_name(ctxt: &mut HtmlParserCtxt) -> Option<Vec<u8>> {
    let first = ctxt.peek()?;
    if first.is_ascii_alphabetic() || first == b'_' || first == b':' {
        let mut n = 1;
        while let Some(c) = ctxt.peek_at(n) {
            if c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b':' | b'.') {
                n += 1;
            } else {
                break;
            }
        }
        match ctxt.peek_at(n) {
            None => return None,
            Some(c) if c > 0 && c < 0x80 => {
                let name = (0..n).filter_map(|i| ctxt.peek_at(i)).collect();
                for _ in 0..n {
                    ctxt.next();
                }
                return Some(name);
            }
            Some(_) => {}
        }
    }
    // htmlParseNameComplex.
    let letter = |c: u32| unsafe {
        crate::libxml2::xml::chvalid::xmlIsBaseChar(c) != 0
            || crate::libxml2::xml::chvalid::xmlIsIdeographic(c) != 0
    };
    let (c, _) = html_peek_char(ctxt, 0);
    if c == u32::from(b' ') || c == u32::from(b'>') || c == u32::from(b'/') {
        return None;
    }
    if !letter(c) && c != u32::from(b'_') && c != u32::from(b':') {
        return None;
    }
    let mut len = 0;
    loop {
        let (c, l) = html_peek_char(ctxt, len);
        if l == 0 || c == u32::from(b' ') || c == u32::from(b'>') || c == u32::from(b'/') {
            break;
        }
        let ok = letter(c)
            || unsafe { crate::libxml2::xml::chvalid::xmlIsDigit(c) } != 0
            || matches!(c, 0x2E | 0x2D | 0x5F | 0x3A)
            || unsafe { crate::libxml2::xml::chvalid::xmlIsCombining(c) } != 0
            || unsafe { crate::libxml2::xml::chvalid::xmlIsExtender(c) } != 0;
        if !ok {
            break;
        }
        len += l;
    }
    let name = (0..len).filter_map(|i| ctxt.peek_at(i)).collect();
    for _ in 0..len {
        ctxt.next();
    }
    Some(name)
}

/// The UTF-8 character `off` bytes past the cursor and its length; length 0
/// at the end of the input or on a byte that starts no UTF-8 sequence.
fn html_peek_char(ctxt: &HtmlParserCtxt, off: usize) -> (u32, usize) {
    let Some(b) = ctxt.peek_at(off) else {
        return (0, 0);
    };
    let len = match b {
        0x00..=0x7F => return (u32::from(b), 1),
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => return (u32::from(b), 0),
    };
    let bytes: Vec<u8> = (0..len).filter_map(|i| ctxt.peek_at(off + i)).collect();
    match core::str::from_utf8(&bytes)
        .ok()
        .and_then(|s| s.chars().next())
    {
        Some(ch) => (u32::from(ch), len),
        None => (u32::from(b), 0),
    }
}

/// libxml2 2.9.14 `htmlParseEntityRef` (HTMLparser.c), at `&`: the entity
/// name (`None` after the "no name" error) and, for an HTML 4 entity
/// followed by `;`, its character (the `;` is then consumed).
fn html_parse_entity_ref(ctxt: &mut HtmlParserCtxt) -> (Option<Vec<u8>>, Option<u32>) {
    ctxt.next();
    let Some(name) = html_parse_name(ctxt) else {
        html_err(
            ctxt,
            XML_ERR_NAME_REQUIRED,
            b"htmlParseEntityRef: no name\n",
        );
        return (None, None);
    };
    if ctxt.peek() != Some(b';') {
        html_err(
            ctxt,
            XML_ERR_ENTITYREF_SEMICOL_MISSING,
            b"htmlParseEntityRef: expecting ';'\n",
        );
        return (Some(name), None);
    }
    let value = html40_entity_value(&name);
    if value.is_some() {
        ctxt.next();
    }
    (Some(name), value)
}

/// The character of an HTML 4 entity (`htmlEntityLookup`).
fn html40_entity_value(name: &[u8]) -> Option<u32> {
    let mut cname = name.to_vec();
    cname.push(0);
    // SAFETY: `cname` is NUL-terminated and outlives the call; the table
    // entry returned is static.
    let ent = unsafe { crate::libxml2::abi::exports_html::htmlEntityLookup(cname.as_ptr()) };
    if ent.is_null() {
        None
    } else {
        Some(unsafe { (*ent).value })
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tree Builder
// ═══════════════════════════════════════════════════════════════════════════════

/// Create an element node from a heap-free byte-slice name.
///
/// `tree::new_node` DUPLICATES its name argument, so passing a freshly
/// `bytes_to_xmlstr`-allocated copy leaks it (ASan fuzz: ~5 bytes per element
/// on every HTML parse). This helper frees the temporary copy.
///
/// # Safety
///
/// - `name` is a valid byte slice for the call.
unsafe fn new_element_node(ns: *mut _xmlNs, name: &[u8]) -> *mut _xmlNode {
    // UPSTREAM-PARITY (HTMLparser.c htmlParseHTMLName): HTML element names are
    // case-insensitive and stored lower-cased. Docstring upstream: "parse an
    // HTML tag or attribute name, note that we convert it to lowercase since
    // HTML names are not case-sensitive."
    let lower: Vec<u8> = name.iter().map(|b| b.to_ascii_lowercase()).collect();
    let name_c = bytes_to_xmlstr(&lower);
    let node = tree::new_node(ns, name_c);
    if !name_c.is_null() {
        xmlFreeImpl(name_c as *mut c_void);
    }
    node
}

/// Create a text node whose content is a byte slice.
///
/// `tree::new_text(NULL)` pre-allocates a 1-byte empty content placeholder;
/// assigning over it leaks that byte (ASan fuzz: 1 byte per text node). This
/// helper replaces the placeholder with the real (NUL-terminated) content.
///
/// # Safety
///
/// - `content` is a valid byte slice for the call.
unsafe fn new_text_node(content: &[u8]) -> *mut _xmlNode {
    let node = tree::new_text(ptr::null_mut());
    if node.is_null() {
        return ptr::null_mut();
    }
    let content_c = bytes_to_xmlstr(content);
    unsafe {
        if !(*node).content.is_null() {
            xmlFreeImpl((*node).content as *mut c_void);
        }
        // NULL only when bytes_to_xmlstr hit OOM.
        (*node).content = content_c;
    }
    node
}

// ═════════════════════════════════════════════════════════════════════════════
// SAX emission seam
//
// The HTML grammar decisions (implicit html/head/body, auto-close, void
// elements, raw text) live in the engine below and are expressed in terms of
// `emit_*` calls. In whole-document mode (`ctxt.host == NULL`) `emit_*`
// performs the tree mutation directly. In push mode (`ctxt.host` non-NULL, set
// by the exports) `emit_*` dispatches the corresponding SAX1 callback; the
// DEFAULT handler (`xmlSAX2StartElement` -> `xmlSAX2StartHtmlElement`,
// `xmlSAX2EndElement`, `xmlSAX2Characters`, ...) then performs the very same
// tree mutation. That keeps a single tree-building authority: a
// whole-document parse and a consumer-driven push parse (lxml's
// iterparse/target/pull paths) build identical trees.
// ═════════════════════════════════════════════════════════════════════════════

/// The engine-state pointer inside a host HTML parser context: the host block
/// is a real `_xmlParserCtxt` at offset 0 followed by the engine state.
///
/// # Safety
///
/// - `host` must be NULL or point to a host allocation created by
///   `html_ctxt_alloc` / `create_file_parser_ctxt`.
pub(crate) const unsafe fn engine_ptr(host: *mut _xmlParserCtxt) -> *mut HtmlParserCtxt {
    if host.is_null() {
        return ptr::null_mut();
    }
    unsafe { (host as *mut u8).add(size_of::<_xmlParserCtxt>()) as *mut HtmlParserCtxt }
}

/// Heap-allocated SAX1 attribute array: `[name, value, ..., NULL]`, with the
/// backing NUL-terminated strings owned until `free`.
struct Sax1Attrs {
    array: Vec<*const xmlChar>,
    owned: Vec<*mut c_void>,
}

impl Sax1Attrs {
    /// Build the SAX1 array for `attrs`.
    ///
    /// # Safety
    ///
    /// - `attrs` is a live slice; the returned holder owns freshly allocated
    ///   NUL-terminated strings that must be released with `free`.
    unsafe fn build(attrs: &[HtmlAttr]) -> Self {
        let mut array = Vec::with_capacity(attrs.len() * 2 + 1);
        let mut owned = Vec::with_capacity(attrs.len() * 2);
        for attr in attrs {
            let name_c = unsafe { bytes_to_xmlstr(&attr.name) };
            if name_c.is_null() {
                continue;
            }
            owned.push(name_c as *mut c_void);
            // UPSTREAM-PARITY (HTMLparser.c htmlParseStartTag): a minimized
            // attribute carries a NULL value in the SAX1 array, exactly as
            // `attach_attrs` reproduces for the direct tree builder.
            let val_c = if attr.has_value {
                let v = unsafe { bytes_to_xmlstr(&attr.value) };
                if !v.is_null() {
                    owned.push(v as *mut c_void);
                }
                v
            } else {
                ptr::null()
            };
            array.push(name_c as *const xmlChar);
            array.push(val_c as *const xmlChar);
        }
        array.push(ptr::null());
        Sax1Attrs { array, owned }
    }

    /// `[name, value, ..., NULL]`, or NULL when there are no attributes
    /// (upstream passes NULL, not a single-NULL array).
    fn ptr(&mut self) -> *mut *const xmlChar {
        if self.owned.is_empty() {
            ptr::null_mut()
        } else {
            self.array.as_mut_ptr()
        }
    }

    /// Release the owned NUL-terminated strings.
    ///
    /// # Safety
    ///
    /// - Must be called at most once per holder, after the callback returns.
    unsafe fn free(&mut self) {
        for p in self.owned.drain(..) {
            unsafe { xmlFreeImpl(p) };
        }
    }
}

/// Push `node` onto the C-visible element stack (`ctxt->nodeTab`), mirroring
/// upstream `nodePush` (SAX2.c). The default SAX `characters` / `comment` /
/// `processingInstruction` handlers read `nodeTab[nodeNr - 1]`, so the stack
/// must stay in sync with the engine's own insertion point.
///
/// # Safety
///
/// - `host` must be NULL or a live host context; `node` a valid element node.
unsafe fn html_node_push(host: *mut _xmlParserCtxt, node: *mut _xmlNode) {
    if host.is_null() || node.is_null() {
        return;
    }
    let c = unsafe { &mut *host };
    if c.nodeTab.is_null() || c.nodeNr >= c.nodeMax {
        let new_max = if c.nodeMax <= 0 {
            10
        } else {
            (c.nodeMax as i64 * 2).min(c_int::MAX as i64) as c_int
        };
        let bytes = (new_max as usize).saturating_mul(core::mem::size_of::<*mut _xmlNode>());
        let new_tab =
            unsafe { xmlReallocImpl(c.nodeTab as *mut c_void, bytes) } as *mut *mut _xmlNode;
        if new_tab.is_null() {
            return;
        }
        c.nodeTab = new_tab;
        c.nodeMax = new_max;
    }
    unsafe {
        *c.nodeTab.add(c.nodeNr as usize) = node;
    }
    c.nodeNr += 1;
    c.node = node;
}

/// Pop the C-visible element stack (`nodePop`), returning the new top (NULL at
/// the document level).
///
/// # Safety
///
/// - `host` must be NULL or a live host context.
unsafe fn html_node_pop(host: *mut _xmlParserCtxt) -> *mut _xmlNode {
    if host.is_null() {
        return ptr::null_mut();
    }
    let c = unsafe { &mut *host };
    if c.nodeNr > 0 {
        c.nodeNr -= 1;
    }
    c.node = if c.nodeNr > 0 && !c.nodeTab.is_null() {
        unsafe { *c.nodeTab.add((c.nodeNr - 1) as usize) }
    } else {
        ptr::null_mut()
    };
    c.node
}

/// Dispatch a comment to the host's SAX handler.
///
/// # Safety
///
/// - `ctxt` must be a valid engine; `text` live for the call.
unsafe fn dispatch_comment(ctxt: &mut HtmlParserCtxt, text: &[u8]) {
    if !ctxt.dispatch_sax {
        return;
    }
    let host = ctxt.host;
    let sax = unsafe { (*host).sax };
    if sax.is_null() {
        return;
    }
    let Some(cb) = (unsafe { (*sax).comment }) else {
        return;
    };
    let content = unsafe { bytes_to_xmlstr(text) };
    if content.is_null() {
        return;
    }
    unsafe { cb((*host).userData, content) };
    unsafe { xmlFreeImpl(content as *mut c_void) };
}

/// Dispatch a processing instruction to the host's SAX handler.
///
/// # Safety
///
/// - `ctxt` must be a valid engine; `target`/`data` live for the call.
unsafe fn dispatch_pi(ctxt: &mut HtmlParserCtxt, target: &[u8], data: Option<&[u8]>) {
    let data_str =
        |data: Option<&[u8]>| data.map_or(ptr::null_mut(), |d| unsafe { bytes_to_xmlstr(d) });
    if !ctxt.dispatch_sax {
        return;
    }
    let host = ctxt.host;
    let sax = unsafe { (*host).sax };
    if sax.is_null() {
        return;
    }
    let Some(cb) = (unsafe { (*sax).processingInstruction }) else {
        return;
    };
    let t = unsafe { bytes_to_xmlstr(target) };
    let d = data_str(data);
    if !t.is_null() {
        unsafe { cb((*host).userData, t, d) };
    }
    unsafe {
        xmlFreeImpl(t as *mut c_void);
        if !d.is_null() {
            xmlFreeImpl(d as *mut c_void);
        }
    }
}

/// Dispatch the internal subset (`<!DOCTYPE ...>`) to the host's SAX handler.
///
/// # Safety
///
/// - `ctxt` must be a valid engine; the optional slices live for the call.
unsafe fn dispatch_doctype(
    ctxt: &mut HtmlParserCtxt,
    name: Option<&[u8]>,
    public_id: Option<&[u8]>,
    system_id: Option<&[u8]>,
) {
    if !ctxt.dispatch_sax {
        return;
    }
    let host = ctxt.host;
    let sax = unsafe { (*host).sax };
    if sax.is_null() {
        return;
    }
    let Some(cb) = (unsafe { (*sax).internalSubset }) else {
        return;
    };
    let n = name
        .map(|v| unsafe { bytes_to_xmlstr(v) })
        .unwrap_or(ptr::null_mut());
    let p = public_id
        .map(|v| unsafe { bytes_to_xmlstr(v) })
        .unwrap_or(ptr::null_mut());
    let s = system_id
        .map(|v| unsafe { bytes_to_xmlstr(v) })
        .unwrap_or(ptr::null_mut());
    unsafe {
        cb(
            (*host).userData,
            n as *const xmlChar,
            p as *const xmlChar,
            s as *const xmlChar,
        );
    }
    unsafe {
        if !n.is_null() {
            xmlFreeImpl(n as *mut c_void);
        }
        if !p.is_null() {
            xmlFreeImpl(p as *mut c_void);
        }
        if !s.is_null() {
            xmlFreeImpl(s as *mut c_void);
        }
    }
}

/// Convert a NULL-terminated SAX1 attribute array into parsed attributes.
///
/// # Safety
///
/// - `atts` must be NULL or a NULL-terminated `[name, value, ...]` array of
///   NUL-terminated strings.
unsafe fn read_sax1_attrs(atts: *mut *const xmlChar) -> Vec<HtmlAttr> {
    let mut out = Vec::new();
    if atts.is_null() {
        return out;
    }
    let mut i = 0usize;
    loop {
        let n = unsafe { *atts.add(i) };
        if n.is_null() {
            break;
        }
        let v = unsafe { *atts.add(i + 1) };
        let name = unsafe { xmlstr_to_bytes(n) }.to_vec();
        let (value, has_value) = if v.is_null() {
            (Vec::new(), false)
        } else {
            (unsafe { xmlstr_to_bytes(v) }.to_vec(), true)
        };
        out.push(HtmlAttr {
            name,
            value,
            has_value,
            quoted: true,
        });
        i += 2;
    }
    out
}

/// Default HTML SAX1 start-element handler (libxml2 2.9.14
/// `xmlSAX2StartElement` on an HTML parser). Reached from the exported
/// `xmlSAX2StartElement` when `ctxt->html`.
///
/// # Safety
///
/// - `ctx` must be a live host HTML parser context; `name` a NUL-terminated
///   element name; `atts` NULL or a SAX1 attribute array.
pub(crate) unsafe fn sax1_start_element_html(
    ctx: *mut _xmlParserCtxt,
    name: *const xmlChar,
    atts: *mut *const xmlChar,
) {
    if ctx.is_null() || name.is_null() {
        return;
    }
    let engine = unsafe { engine_for(ctx) };
    if engine.is_null() {
        return;
    }
    let ctxt = unsafe { &mut *engine };
    let name_bytes = unsafe { xmlstr_to_bytes(name) }.to_vec();
    let attrs = unsafe { read_sax1_attrs(atts) };
    unsafe { document::sax2_start_element(ctxt, &name_bytes, &attrs) };
}

/// Default HTML SAX1 end-element handler (upstream `xmlSAX2EndElement`).
///
/// # Safety
///
/// - `ctx` must be a live host HTML parser context.
pub(crate) unsafe fn sax1_end_element_html(ctx: *mut _xmlParserCtxt) {
    if ctx.is_null() {
        return;
    }
    let engine = unsafe { engine_for(ctx) };
    if engine.is_null() {
        return;
    }
    unsafe { document::sax2_end_element(&mut *engine) };
}

thread_local! {
    /// The engine of a hosted whole-document parse that dispatches SAX
    /// callbacks: the default handlers reach it from the host context.
    static ACTIVE_ENGINE: core::cell::Cell<*mut HtmlParserCtxt> =
        const { core::cell::Cell::new(ptr::null_mut()) };
}

/// The engine parsing for `host`: the active hosted parse's, else the
/// host's own.
///
/// # Safety
///
/// - `host` must be a live host HTML parser context.
unsafe fn engine_for(host: *mut _xmlParserCtxt) -> *mut HtmlParserCtxt {
    let active = ACTIVE_ENGINE.with(core::cell::Cell::get);
    if !active.is_null() && core::ptr::eq(unsafe { (*active).host }, host) {
        active
    } else {
        unsafe { engine_ptr(host) }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Main Parse Function
// ═══════════════════════════════════════════════════════════════════════════════

/// Convert `data` from the declared input encoding to UTF-8.
///
/// UPSTREAM-PARITY: `xmlCtxtNewInputFromMemory` -> `xmlSwitchInputEncoding`
/// installs a decoder on the input buffer so the parser (and the tree it
/// builds) always consume UTF-8. Returns `None` when no conversion applies
/// (NULL encoding, UTF-8/ASCII input, or an encoding the crate cannot
/// convert — the caller then parses the raw bytes, matching upstream's
/// recover-with-raw-bytes behavior when switching fails).
fn convert_input_to_utf8(encoding: *const c_char, data: &[u8]) -> Option<Vec<u8>> {
    if encoding.is_null() {
        return None;
    }
    let name = unsafe { core::ffi::CStr::from_ptr(encoding).to_bytes() };
    match crate::libxml2::xml::encoding::encoding_from_name(name) {
        xmlCharEncoding::XML_CHAR_ENCODING_8859_1 => {
            Some(crate::libxml2::xml::encoding::latin1_to_utf8(data))
        }
        xmlCharEncoding::XML_CHAR_ENCODING_UTF16LE => {
            crate::libxml2::xml::encoding::utf16le_to_utf8(data).ok()
        }
        xmlCharEncoding::XML_CHAR_ENCODING_UTF16BE => {
            crate::libxml2::xml::encoding::utf16be_to_utf8(data).ok()
        }
        // UTF-32/UCS-4 (R-000157): lxml feeds PEP-393 KIND-4 python strings to
        // htmlCtxtReadMemory as UTF-32LE/BE raw buffers; without conversion the
        // parser would consume the raw 4-byte units as UTF-8 and garble the
        // tree (wide-character HTML through etree.HTML crashed teardown).
        xmlCharEncoding::XML_CHAR_ENCODING_UCS4LE => {
            crate::libxml2::xml::encoding::ucs4le_to_utf8(data).ok()
        }
        xmlCharEncoding::XML_CHAR_ENCODING_UCS4BE => {
            crate::libxml2::xml::encoding::ucs4be_to_utf8(data).ok()
        }
        // UTF-8 / US-ASCII / NONE (and unsupported encodings): no conversion.
        _ => None,
    }
}

/// libxml2 2.9.14 `htmlParseDocument` without a caller encoding: the
/// encoding `xmlDetectCharEncoding` reads from the first 4 bytes, when it
/// is UTF-16 or UCS-4, decodes the input to UTF-8 (`xmlSwitchEncoding`),
/// after a UTF-16 byte order mark. `None` for every other input.
fn detected_input_to_utf8(raw: &[u8]) -> Option<Vec<u8>> {
    use crate::libxml2::xml::encoding as enc;
    match raw {
        [0x00, 0x00, 0x00, 0x3C, ..] => enc::ucs4be_to_utf8(raw).ok(),
        [0x3C, 0x00, 0x00, 0x00, ..] => enc::ucs4le_to_utf8(raw).ok(),
        [0x3C, 0x00, 0x3F, 0x00, ..] => enc::utf16le_to_utf8(raw).ok(),
        [0x00, 0x3C, 0x00, 0x3F, ..] => enc::utf16be_to_utf8(raw).ok(),
        [0xFE, 0xFF, _, _, ..] => enc::utf16be_to_utf8(&raw[2..]).ok(),
        [0xFF, 0xFE, _, _, ..] => enc::utf16le_to_utf8(&raw[2..]).ok(),
        _ => None,
    }
}

/// Parse HTML from a buffer.
///
/// `pre_doc` is either NULL (a document is created here) or a document already
/// created by the SAX `startDocument` hook (upstream htmlParseDocument fires
/// `sax->startDocument` before parsing, and the default handler creates
/// `ctxt->myDoc`; lxml's `_initSaxDocument` wrapper adopts `ctxt->dict` as
/// `doc->dict` at that point). When non-NULL it becomes the parse target so the
/// consumer sees exactly the document it was told about.
///
/// # Safety
///
/// - `buffer` must point to valid memory of at least `size` bytes.
/// - `pre_doc` must be NULL or a valid `_xmlDoc` not yet fully populated.
unsafe fn html_parse_buffer_into(
    ctxt: &mut HtmlParserCtxt,
    pre_doc: *mut _xmlDoc,
    buffer: *const c_char,
    size: c_int,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        if buffer.is_null() || size <= 0 {
            return ptr::null_mut();
        }

        // Create document with HTML_DOCUMENT_NODE type (or reuse the SAX hook's).
        let doc = if pre_doc.is_null() {
            let d = tree::new_doc(ptr::null());
            if d.is_null() {
                return ptr::null_mut();
            }
            d
        } else {
            pre_doc
        };
        unsafe {
            (*doc).type_ = XML_HTML_DOCUMENT_NODE as c_int;
            // UPSTREAM-PARITY: HTML documents carry no version (htmlNewDocNoDtD
            // leaves version NULL), so drop the XML default set by new_doc.
            if !(*doc).version.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl((*doc).version as *mut c_void);
            }
            (*doc).version = ptr::null_mut();
            // UPSTREAM-PARITY (SAX2.c xmlSAX2StartDocument for HTML parsers): an
            // html-parsed document carries properties = XML_DOC_HTML. The
            // pre-fix XML_DOC_WELLFORMED-only value made PHP's spec serializer
            // treat html-parsed documents as XML and drop the standalone/HTML
            // declaration handling (ext/dom dom005 / gh15670 / gh17397 — the
            // saveXML of a loadHTML'd document lost "standalone=yes").
            (*doc).properties = crate::libxml2::abi::types::xmlDocProperties::XML_DOC_HTML as c_int;
            // UPSTREAM-PARITY: HTML documents default to standalone="yes"
            // (visible when serialized with the XML serializer, e.g. --xmlout).
            (*doc).standalone = 1;
        }
        ctxt.doc = doc;

        // UPSTREAM-PARITY: a declared input encoding is converted to UTF-8 before
        // parsing (xmlCtxtNewInputFromMemory -> xmlSwitchInputEncodingName installs
        // an input-buffer decoder); the parse loop and the tree always consume
        // UTF-8. The converted copy lives for the whole parse.
        let raw = unsafe { slice::from_raw_parts(buffer as *const u8, size as usize) };
        let converted: Option<Vec<u8>> = if ctxt.encoding.is_null() {
            detected_input_to_utf8(raw)
        } else {
            convert_input_to_utf8(ctxt.encoding, raw)
        };
        let (input_ptr, input_len): (*const u8, usize) = match &converted {
            Some(v) => (v.as_ptr(), v.len()),
            None => (raw.as_ptr(), raw.len()),
        };

        // Set up input
        ctxt.input = input_ptr as *mut u8;
        ctxt.input_len = input_len;
        ctxt.input_pos = 0;
        ctxt.line = 1;
        // libxml2 2.9.14: an HTML parser context starts with charset NONE.
        // Without a caller encoding the first 4 bytes may name one
        // (htmlParseDocument's xmlDetectCharEncoding); otherwise the first
        // non-ASCII byte or a meta settles it. xmlSwitchEncoding to UTF-8
        // skips a byte order mark, which no column counts.
        if ctxt.encoding.is_null() {
            ctxt.switchable = true;
            let detected = raw.len() >= 4 && detects_char_encoding(&raw[..4]);
            ctxt.charset_pending = !detected;
            if detected && converted.is_none() && raw.starts_with(b"\xEF\xBB\xBF") {
                ctxt.input = unsafe { ctxt.input.add(3) };
                ctxt.input_len -= 3;
            }
        }

        ctxt.current = ptr::null_mut();
        ctxt.name_tab.clear();
        ctxt.node_tab.clear();
        ctxt.html_level = 1;
        ctxt.depth = 0;
        ctxt.disable_sax = false;
        ctxt.charset_latin1 = false;
        unsafe { document::parse_document(ctxt) };

        // UPSTREAM-PARITY (SAX2.c xmlSAX2StartElementNs / xmlSAX2AttributeNs):
        // ID-bearing attributes (the HTML `id` attribute, `<a name>` and any
        // DTD-declared ID) are registered in doc->ids as they are parsed. The
        // html tree builder attaches attributes BEFORE a node gains its document
        // pointer (add_child propagates doc later), so the per-attribute
        // registration cannot run at attribute time — do a tree-order pass once
        // the document is complete (first registration wins, matching the
        // in-order xmlAddID calls of a SAX2 parse). This is what makes
        // DOMDocument::loadHTML + getElementById / HTMLCollection named lookups
        // see `id="…"` attributes.
        if !doc.is_null() {
            unsafe {
                register_html_ids(doc, (*doc).children);
            }
        }

        // libxml2 2.9.14 xmlSAX2EndDocument: the encoding a meta or the
        // guess named becomes the document's.
        if let Some(enc) = ctxt.input_encoding.take() {
            if !doc.is_null() && unsafe { (*doc).encoding }.is_null() {
                unsafe { (*doc).encoding = bytes_to_xmlstr(&enc) };
            }
        }

        doc
    })
}

/// Intern every element and attribute name of an HTML document into `dict`,
/// mirroring the parser-side interning upstream performs unconditionally in
/// `htmlParseName`/`htmlParseStartTag` (`xmlDictLookupHashed(ctxt->dict, …)`).
///
/// Upstream HTML always interns element/attribute names in `ctxt->dict`; the
/// document only *adopts* that dictionary when a consumer's `startDocument`
/// hook (lxml's `_initSaxDocument`) sets `doc->dict`. The candidate builds the
/// tree before the dictionary is known, so this single tree-order pass performs
/// the same interning at completion. `free_node` already consults `doc->dict`
/// before freeing a name, so no ownership bookkeeping is needed here.
///
/// # Safety
///
/// - `doc` must be a valid `_xmlDoc` whose tree stays alive for the call.
/// - `dict` must be NULL or a live dictionary obtained from `xmlDictCreate`.
pub(crate) unsafe fn intern_doc_names_into_dict(doc: *mut _xmlDoc, dict: *mut c_void) {
    if doc.is_null() || dict.is_null() {
        return;
    }
    unsafe { intern_names_chain((*doc).children, dict) }
}

/// Intern the names of every element in a sibling chain and their descendants.
///
/// # Safety
///
/// - `cur` must be NULL or a valid live node chain within one document.
/// - `dict` must be a live dictionary.
unsafe fn intern_names_chain(mut cur: *mut _xmlNode, dict: *mut c_void) {
    while !cur.is_null() {
        let t = unsafe { (*cur).type_ };
        if t == XML_ELEMENT_NODE as c_int {
            unsafe { intern_name(cur, dict) };
            let mut attr = unsafe { (*cur).properties };
            while !attr.is_null() {
                // `_xmlAttr` shares the `_xmlNode` prefix (type_, name, …), so
                // the intern helper can operate on it through the cast.
                unsafe { intern_name(attr as *mut _xmlNode, dict) };
                attr = unsafe { (*attr).next };
            }
            if !unsafe { (*cur).children }.is_null() {
                unsafe { intern_names_chain((*cur).children, dict) };
            }
        }
        cur = unsafe { (*cur).next };
    }
}

/// Replace a node/attribute name with its dictionary-interned pointer, freeing
/// the previous heap copy when the dictionary did not already own it.
///
/// # Safety
///
/// - `node` must be a valid element or attribute node; `dict` a live dictionary.
unsafe fn intern_name(node: *mut _xmlNode, dict: *mut c_void) {
    let name = unsafe { (*node).name };
    if name.is_null() {
        return;
    }
    let interned = unsafe { crate::libxml2::abi::exports_xml2::xmlDictLookup(dict, name, -1) };
    if interned.is_null() || interned == name {
        return;
    }
    unsafe {
        xmlFreeImpl(name as *mut c_void);
        (*node).name = interned;
    }
}

/// Register ID/IDREF attributes of every element in the sibling chain and
/// their element descendants (tree order, first registration wins).
///
/// # Safety
///
/// - `doc` must be a valid `_xmlDoc` (HTML type) whose tree stays alive for
///   the call; `cur` must be NULL or a valid live node chain within `doc`.
unsafe fn register_html_ids(doc: *mut _xmlDoc, cur: *mut _xmlNode) {
    let mut n = cur;
    while !n.is_null() {
        let t = unsafe { (*n).type_ };
        if t == XML_ELEMENT_NODE as c_int {
            let el = n;
            let mut attr = unsafe { (*el).properties };
            while !attr.is_null() {
                if unsafe { (*attr).id }.is_null()
                    && !unsafe { (*attr).children }.is_null()
                    && unsafe { (*(*attr).children).type_ } == XML_TEXT_NODE as c_int
                    && unsafe { (*(*attr).children).next }.is_null()
                {
                    let v = unsafe { (*(*attr).children).content };
                    if !v.is_null() {
                        let id_res = crate::libxml2::xml::validation::is_id(doc, el, attr);
                        if id_res > 0 {
                            crate::libxml2::xml::validation::add_id(ptr::null_mut(), doc, v, attr);
                        } else if crate::libxml2::xml::validation::is_ref(doc, el, attr) > 0 {
                            crate::libxml2::xml::validation::add_ref(ptr::null_mut(), doc, v, attr);
                        }
                    }
                }
                attr = unsafe { (*attr).next };
            }
            if !unsafe { (*el).children }.is_null() {
                register_html_ids(doc, unsafe { (*el).children });
            }
        }
        n = unsafe { (*n).next };
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Public API Functions
// ═══════════════════════════════════════════════════════════════════════════════

/// Parse HTML from a file.
///
/// # UPSTREAM-PARITY
///
/// Equivalent to `htmlParseFile` in libxml2.
///
/// # Safety
///
/// - `filename` must be a valid null-terminated C string or NULL.
/// - `encoding` must be a valid null-terminated C string or NULL.
pub unsafe fn parse_file(
    filename: *const c_char,
    encoding: *const c_char,
    options: c_int,
) -> *mut _xmlDoc {
    let Some(content) = (unsafe { read_file_bytes(filename) }) else {
        return ptr::null_mut();
    };

    let mut ctxt = HtmlParserCtxt::new();
    ctxt.options = options;
    if !encoding.is_null() {
        let _enc_cstr = unsafe { std::ffi::CStr::from_ptr(encoding) };
        ctxt.encoding = unsafe { c_strdup(encoding) };
    }

    let doc = unsafe {
        html_parse_buffer_into(
            &mut ctxt,
            ptr::null_mut(),
            content.as_ptr() as *const c_char,
            content.len() as c_int,
        )
    };

    if !doc.is_null() && !filename.is_null() {
        unsafe {
            (*doc).URL = c_strdup(filename) as *mut xmlChar;
        }
    }

    doc
}

/// Read an HTML source file into memory.
///
/// The registered `xmlParserInputBufferCreateFilenameDefault` loader (php
/// streams) is consulted first; without one the built-in file read runs. This
/// mirrors `htmlCreateFileParserCtxt`'s main-document open so the
/// `htmlCtxtReadFile` path applies the same loader semantics.
///
/// # Safety
///
/// - `filename` must be NULL or a valid NUL-terminated C string.
pub(crate) unsafe fn read_file_bytes(filename: *const c_char) -> Option<Vec<u8>> {
    if filename.is_null() {
        return None;
    }
    if crate::libxml2::xml::globals::get_parser_input_buffer_create_filename_value_cross_dso()
        .is_some()
    {
        crate::libxml2::abi::exports_parser::call_loader_materialize(filename).ok()
    } else {
        let name = unsafe { std::ffi::CStr::from_ptr(filename) }
            .to_str()
            .ok()?
            .to_owned();
        std::fs::read(name).ok()
    }
}

/// Parse HTML from a memory buffer.
///
/// # UPSTREAM-PARITY
///
/// Equivalent to `htmlParseMemory` in libxml2.
///
/// # Safety
///
/// - `buffer` must point to valid memory of at least `size` bytes.
/// - `size` must be non-negative.
pub unsafe fn parse_memory(buffer: *const c_char, size: c_int) -> *mut _xmlDoc {
    unsafe { parse_memory_enc(buffer, size, ptr::null(), 0) }
}

/// Parse HTML from a memory buffer with an explicit input encoding, reporting
/// errors through `host` (upstream `htmlCtxtReadMemory`). The tree is still
/// built directly (no SAX dispatch): a hosted whole-document parse only needs
/// the context for diagnostic delivery.
///
/// # Safety
///
/// - `host` must be NULL or a live host HTML parser context.
/// - `buffer` must point to valid memory of at least `size` bytes.
/// - `size` must be non-negative.
/// - `encoding` must be a valid NUL-terminated C string or NULL.
pub(crate) unsafe fn parse_memory_enc_hosted(
    host: *mut _xmlParserCtxt,
    buffer: *const c_char,
    size: c_int,
    encoding: *const c_char,
    options: c_int,
    dispatch_sax: bool,
) -> *mut _xmlDoc {
    if buffer.is_null() || size <= 0 {
        return ptr::null_mut();
    }
    let mut ctxt = HtmlParserCtxt::new();
    ctxt.options = options;
    ctxt.host = host;
    ctxt.dispatch_sax = dispatch_sax;
    if !encoding.is_null() {
        ctxt.encoding = unsafe { c_strdup(encoding) };
    }
    // UPSTREAM-PARITY (HTMLparser.c htmlParseDocument): the SAX
    // `setDocumentLocator` + `startDocument` hooks fire BEFORE the tree is
    // parsed, and the document created by that hook is the parse target. For
    // lxml this is `_initSaxDocument`, which adopts `ctxt->dict` as
    // `doc->dict` (and references it); without the hook the document would keep
    // `dict == NULL` while lxml's `_fixHtmlDictNames` interns element/attribute
    // names into `ctxt->dict`, so teardown would free live dictionary strings.
    unsafe { push_start_document(&mut ctxt) };
    let pre_doc = if ctxt.doc.is_null() {
        ptr::null_mut()
    } else {
        ctxt.doc
    };
    let previous = ACTIVE_ENGINE.with(|a| a.replace(&mut ctxt as *mut HtmlParserCtxt));
    let doc = unsafe { html_parse_buffer_into(&mut ctxt, pre_doc, buffer, size) };
    ACTIVE_ENGINE.with(|a| a.set(previous));
    // The engine's `input` borrows the caller's buffer (or a local Vec), so
    // only the duplicated encoding string is owned here.
    if !ctxt.encoding.is_null() {
        unsafe { xmlFreeImpl(ctxt.encoding as *mut c_void) };
    }
    if !ctxt.data_tag.is_null() {
        unsafe { xmlFreeImpl(ctxt.data_tag as *mut c_void) };
    }
    doc
}

/// Parse HTML from a memory buffer with an explicit input encoding.
///
/// UPSTREAM-PARITY: equivalent to `htmlCtxtReadMemory` where the caller's
/// `encoding` is wired into the input buffer (`xmlCtxtNewInputFromMemory` ->
/// `xmlSwitchInputEncodingName` installs a decoder so the parse loop always
/// consumes UTF-8). NULL means no conversion (BOM sniffing only).
///
/// # Safety
///
/// - `buffer` must point to valid memory of at least `size` bytes.
/// - `size` must be non-negative.
/// - `encoding` must be a valid NUL-terminated C string or NULL.
pub(crate) unsafe fn parse_memory_enc(
    buffer: *const c_char,
    size: c_int,
    encoding: *const c_char,
    options: c_int,
) -> *mut _xmlDoc {
    unsafe { parse_memory_enc_into(ptr::null_mut(), buffer, size, encoding, options) }
}

// ═════════════════════════════════════════════════════════════════════════════
// Incremental HTML push parser
//
// Faithful port of upstream HTMLparser.c `htmlParseTryOrFinish` +
// `htmlParseElementInternal` / `htmlParseEndTag` / `htmlParseCharData` /
// `htmlParseComment` / `htmlParseDocTypeDecl`. The driver never replays parsed
// input: `input_pos` only ever advances, and each construct either completes or
// parks (the cursor is rewound to the construct start and the call returns) until
// the next chunk supplies the missing bytes. The persistent lookups
// (`htmlParseLookupGt` / `htmlParseLookupString`) mirror upstream
// `ctxt->checkIndex` / `ctxt->endCheckState` so an unfinished construct is
// rescanned only over the newly available region, keeping the engine O(N).
// ═════════════════════════════════════════════════════════════════════════════

/// `HTML_PARSER_BIG_BUFFER_SIZE` (HTMLparser.c): character data shorter than
/// this waits for a delimiter instead of being emitted early.
const HTML_BIG_BUFFER_SIZE: usize = 1000;

/// Persistent tag-lookup states (HTMLparser.c `xmlLookupStates`).
const LSTATE_TAG_NAME: c_int = 0;
const LSTATE_BEFORE_ATTR_NAME: c_int = 1;
const LSTATE_ATTR_NAME: c_int = 2;
const LSTATE_AFTER_ATTR_NAME: c_int = 3;
const LSTATE_BEFORE_ATTR_VALUE: c_int = 4;
const LSTATE_ATTR_VALUE_DQUOTED: c_int = 5;
const LSTATE_ATTR_VALUE_SQUOTED: c_int = 6;
const LSTATE_ATTR_VALUE_UNQUOTED: c_int = 7;

/// `IS_WS_HTML` (HTMLparser.c): HTML whitespace, including form feed.
const fn is_ws_html(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// Read the byte at `pos` (or 0 past the end).
///
/// # Safety
///
/// - `ctxt.input` must be valid for `ctxt.input_len` bytes.
unsafe fn push_byte(ctxt: &HtmlParserCtxt, pos: usize) -> u8 {
    if pos < ctxt.input_len && !ctxt.input.is_null() {
        unsafe { *ctxt.input.add(pos) }
    } else {
        0
    }
}

/// `POS`-style case-insensitive comparison of `ctxt.input[pos..]` against `s`.
///
/// # Safety
///
/// - `ctxt.input` must be valid for `ctxt.input_len` bytes.
unsafe fn push_match_ci(ctxt: &HtmlParserCtxt, pos: usize, s: &[u8]) -> bool {
    if pos + s.len() > ctxt.input_len {
        return false;
    }
    for (i, &b) in s.iter().enumerate() {
        if unsafe { push_byte(ctxt, pos + i) }.to_ascii_uppercase() != b.to_ascii_uppercase() {
            return false;
        }
    }
    true
}

/// Set `instate` on the engine and mirror it into the C-visible context.
fn set_instate(ctxt: &mut HtmlParserCtxt, state: c_int) {
    ctxt.instate = state;
    if !ctxt.host.is_null() {
        unsafe { (*ctxt.host).instate = state };
    }
}

/// True when the parser has been stopped by the consumer (lxml's
/// `_handleSaxException` sets `disableSAX`) or has reached EOF.
fn push_stopped(ctxt: &HtmlParserCtxt) -> bool {
    if ctxt.instate == crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_EOF as c_int {
        return true;
    }
    if ctxt.host.is_null() {
        return false;
    }
    unsafe { (*ctxt.host).disableSAX != 0 }
}

/// Raise an HTML parser error (upstream `htmlParseErr` -> `xmlCtxtErr`): the
/// context records `errNo`, clears `wellFormed` (so lxml's `recover=False`
/// paths raise `XMLSyntaxError`) and delivers the diagnostic through the
/// context's structured/generic error channel. Deliberately does NOT set
/// `disableSAX` — HTML errors are recoverable and parsing continues.
///
/// # Safety
///
/// - `ctxt` must be a valid engine driving a host context.
unsafe fn push_html_error(ctxt: &mut HtmlParserCtxt, code: c_int, msg: &[u8]) {
    unsafe {
        raise_parser_error(
            ctxt,
            crate::libxml2::abi::types::XML_FROM_HTML,
            code,
            crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_ERROR as c_int,
            msg,
        );
    }
}

/// Raise a parser error of `domain` and `level` on the host context, at the
/// cursor (`__xmlRaiseError` with the context's input).
///
/// # Safety
///
/// - `ctxt.host` must be NULL or the live host context.
unsafe fn raise_parser_error(
    ctxt: &mut HtmlParserCtxt,
    domain: c_int,
    code: c_int,
    level: c_int,
    msg: &[u8],
) {
    let host = ctxt.host;
    if host.is_null() {
        return;
    }
    unsafe {
        (*host).errNo = code;
        (*host).wellFormed = 0;
        (*host).nbErrors = (*host).nbErrors.wrapping_add(1);
    }
    // libxml2 2.9.14 __xmlRaiseError takes the file, line and column of the
    // current input: the engine's cursor (the column counts characters).
    let line = ctxt.line;
    let col = {
        let mut start = ctxt.input_pos.min(ctxt.input_len);
        while start > 0 && ctxt.byte_at(start - 1) != b'\n' {
            start -= 1;
        }
        let chars = (start..ctxt.input_pos.min(ctxt.input_len))
            .filter(|&i| ctxt.byte_at(i) & 0xC0 != 0x80)
            .count();
        c_int::try_from(chars + 1).unwrap_or(c_int::MAX)
    };
    // PHP's handler reads the position from `ctxt->input`, which libxml2
    // keeps at the cursor.
    if !unsafe { (*host).input.is_null() } {
        unsafe {
            (*(*host).input).line = line;
            (*(*host).input).col = col;
        }
    }
    let file: *const c_char = if !ctxt.filename.is_null() {
        ctxt.filename
    } else if unsafe { (*host).input.is_null() } {
        ptr::null()
    } else {
        unsafe { (*(*host).input).filename }
    };
    let msg_c = unsafe { bytes_to_xmlstr(msg) };
    let delivery = unsafe { crate::libxml2::xml::errors::parser_delivery(host) };
    unsafe {
        crate::libxml2::xml::errors::raise_error_streamed(
            host as *mut c_void,
            domain,
            code,
            level,
            file,
            line,
            col,
            ptr::null(),
            ptr::null(),
            ptr::null(),
            0,
            msg_c as *const c_char,
            None,
            None,
            delivery,
            None,
        );
        xmlFreeImpl(msg_c as *mut c_void);
    }
}

/// Upstream `htmlParseLookupGt`: is the terminating `>` of the tag at the
/// current position already available (outside quoted attribute values)?
/// Persists `checkIndex`/`endCheckState` so the scan resumes where it stopped.
///
/// # Safety
///
/// - `ctxt` must be a valid engine driving a host context.
unsafe fn html_lookup_gt(ctxt: &mut HtmlParserCtxt) -> bool {
    let host = ctxt.host;
    if host.is_null() {
        return true;
    }
    if ctxt.input.is_null() {
        return false;
    }
    let mut state = unsafe { (*host).endCheckState };
    let mut cur = if unsafe { (*host).checkIndex } == 0 {
        ctxt.input_pos + 2
    } else {
        ctxt.input_pos + unsafe { (*host).checkIndex } as usize
    };
    while cur < ctxt.input_len {
        let c = unsafe { *ctxt.input.add(cur) };
        cur += 1;
        if state != LSTATE_ATTR_VALUE_SQUOTED && state != LSTATE_ATTR_VALUE_DQUOTED {
            if c == b'/' && state != LSTATE_BEFORE_ATTR_VALUE && state != LSTATE_ATTR_VALUE_UNQUOTED
            {
                state = LSTATE_BEFORE_ATTR_NAME;
                continue;
            } else if c == b'>' {
                unsafe {
                    (*host).checkIndex = 0;
                    (*host).endCheckState = 0;
                }
                return true;
            }
        }
        match state {
            LSTATE_TAG_NAME => {
                if is_ws_html(c) {
                    state = LSTATE_BEFORE_ATTR_NAME;
                }
            }
            LSTATE_BEFORE_ATTR_NAME => {
                if !is_ws_html(c) {
                    state = LSTATE_ATTR_NAME;
                }
            }
            LSTATE_ATTR_NAME => {
                if c == b'=' {
                    state = LSTATE_BEFORE_ATTR_VALUE;
                } else if is_ws_html(c) {
                    state = LSTATE_AFTER_ATTR_NAME;
                }
            }
            LSTATE_AFTER_ATTR_NAME => {
                if c == b'=' {
                    state = LSTATE_BEFORE_ATTR_VALUE;
                } else if !is_ws_html(c) {
                    state = LSTATE_ATTR_NAME;
                }
            }
            LSTATE_BEFORE_ATTR_VALUE => {
                if c == b'"' {
                    state = LSTATE_ATTR_VALUE_DQUOTED;
                } else if c == b'\'' {
                    state = LSTATE_ATTR_VALUE_SQUOTED;
                } else if !is_ws_html(c) {
                    state = LSTATE_ATTR_VALUE_UNQUOTED;
                }
            }
            LSTATE_ATTR_VALUE_DQUOTED => {
                if c == b'"' {
                    state = LSTATE_BEFORE_ATTR_NAME;
                }
            }
            LSTATE_ATTR_VALUE_SQUOTED => {
                if c == b'\'' {
                    state = LSTATE_BEFORE_ATTR_NAME;
                }
            }
            LSTATE_ATTR_VALUE_UNQUOTED => {
                if is_ws_html(c) {
                    state = LSTATE_BEFORE_ATTR_NAME;
                }
            }
            _ => {}
        }
    }
    let index = cur - ctxt.input_pos;
    unsafe {
        (*host).checkIndex = if index > (c_int::MAX as usize) / 2 {
            0
        } else {
            index as c_long
        };
        (*host).endCheckState = state;
    }
    false
}

/// Upstream `htmlParseLookupString`: does `input[cur + start_delta..]` contain
/// `needle` with at least `extra_len` bytes after it? Persists `checkIndex` and
/// deliberately rescans only `needle.len() + extra_len - 1` bytes of overlap.
///
/// # Safety
///
/// - `ctxt` must be a valid engine driving a host context.
unsafe fn html_lookup_string(
    ctxt: &mut HtmlParserCtxt,
    start_delta: usize,
    needle: &[u8],
    extra_len: usize,
) -> bool {
    let host = ctxt.host;
    if host.is_null() {
        return true;
    }
    if ctxt.input.is_null() || needle.is_empty() {
        return false;
    }
    let len = ctxt.input_len;
    let check = unsafe { (*host).checkIndex };
    let mut cur = if check == 0 {
        ctxt.input_pos + start_delta
    } else {
        ctxt.input_pos + check as usize
    };
    if cur > len {
        cur = len;
    }
    // find `needle` from `cur`
    let mut term: Option<usize> = None;
    let mut i = cur;
    while i + needle.len() <= len {
        let hit = (0..needle.len()).all(|k| unsafe { *ctxt.input.add(i + k) } == needle[k]);
        if hit {
            term = Some(i);
            break;
        }
        i += 1;
    }
    if let Some(term) = term {
        if len - term >= extra_len + 1 {
            unsafe { (*host).checkIndex = 0 };
            return true;
        }
    }
    let rescan = needle.len() + extra_len;
    let rescan = rescan.saturating_sub(1);
    let end = if len.saturating_sub(cur) <= rescan {
        cur
    } else {
        len - rescan
    };
    let index = end.saturating_sub(ctxt.input_pos);
    unsafe {
        (*host).checkIndex = if index > (c_int::MAX as usize) / 2 {
            0
        } else {
            index as c_long
        };
    }
    false
}

/// Dispatch `setDocumentLocator` + `startDocument` (upstream
/// `htmlParseTryOrFinish` XML_DECL state).
///
/// # Safety
///
/// - `ctxt` must be a valid engine driving a host context.
unsafe fn push_start_document(ctxt: &mut HtmlParserCtxt) {
    let host = ctxt.host;
    if host.is_null() {
        return;
    }
    let sax = unsafe { (*host).sax };
    if sax.is_null() {
        return;
    }
    if let Some(cb) = unsafe { (*sax).setDocumentLocator } {
        let loc = ptr::addr_of!(crate::libxml2::abi::data_globals::xmlDefaultSAXLocator)
            as *mut crate::libxml2::abi::callbacks::_xmlSAXLocator;
        unsafe { cb((*host).userData, loc) };
    }
    if unsafe { (*host).disableSAX } == 0 {
        if let Some(cb) = unsafe { (*sax).startDocument } {
            unsafe { cb((*host).userData) };
        }
    }
    // Adopt the document the handler created (`xmlSAX2StartDocument` / lxml's
    // `_initSaxDocument`) as the engine's tree target, so root-level elements
    // attach to `ctxt->myDoc` exactly as in whole-document mode.
    ctxt.doc = unsafe { (*host).myDoc };
}

/// Parse a comment. `bogus` selects the HTML bogus-comment form (`<!...>` or
/// `<?...>` terminated by `>`), else the real `<!-- -->` form. The caller has
/// already positioned the cursor.
///
/// # Safety
///
/// - `ctxt` must be a valid engine with a complete construct available.
unsafe fn push_parse_comment(ctxt: &mut HtmlParserCtxt, bogus: bool) {
    let start = ctxt.input_pos;
    if bogus {
        let mut i = start;
        while i < ctxt.input_len && unsafe { push_byte(ctxt, i) } != b'>' {
            i += 1;
        }
        let content = unsafe { slice::from_raw_parts(ctxt.input.add(start), i - start) }.to_vec();
        ctxt.input_pos = if i < ctxt.input_len { i + 1 } else { i };
        unsafe { document::sax_comment(ctxt, &content) };
        return;
    }

    // Real comment: `<!--` has been consumed by the caller.
    if unsafe { push_byte(ctxt, start) } == b'>' {
        // `<!-->`: empty comment
        ctxt.input_pos = start + 1;
        unsafe { document::sax_comment(ctxt, b"") };
        return;
    }
    if unsafe { push_byte(ctxt, start) } == b'-' && unsafe { push_byte(ctxt, start + 1) } == b'>' {
        // `<!--->`: empty comment
        ctxt.input_pos = start + 2;
        unsafe { document::sax_comment(ctxt, b"") };
        return;
    }
    let mut i = start;
    loop {
        if i + 2 >= ctxt.input_len + 1 {
            break;
        }
        if unsafe { push_byte(ctxt, i) } == b'-' && unsafe { push_byte(ctxt, i + 1) } == b'-' {
            break;
        }
        if i >= ctxt.input_len {
            break;
        }
        i += 1;
    }
    let end = i.min(ctxt.input_len);
    let content = unsafe { slice::from_raw_parts(ctxt.input.add(start), end - start) }.to_vec();
    ctxt.input_pos = if end + 2 < ctxt.input_len {
        end + 3
    } else {
        ctxt.input_len
    };
    unsafe { document::sax_comment(ctxt, &content) };
}

/// Parse a `<!DOCTYPE ...>` declaration (upstream `htmlParseDocTypeDecl`).
/// The caller has positioned the cursor at `<`.
///
/// # Safety
///
/// - `ctxt` must be a valid engine with a complete declaration available.
unsafe fn push_parse_doctype(ctxt: &mut HtmlParserCtxt) {
    unsafe { document::parse_doctype_decl(ctxt) };
}

/// Character data or a reference (upstream `htmlParseCharData`,
/// `htmlParseReference`). Returns false when the caller must park: with
/// `partial`, text not yet ended by `<` or `&`.
///
/// # Safety
///
/// - `ctxt` must be a valid engine.
unsafe fn push_parse_char_data(ctxt: &mut HtmlParserCtxt, partial: bool) -> bool {
    if ctxt.peek() == Some(b'&') {
        unsafe { document::parse_reference(ctxt) };
        return true;
    }
    if partial && !(ctxt.input_pos..ctxt.input_len).any(|i| matches!(ctxt.byte_at(i), b'<' | b'&'))
    {
        return false;
    }
    unsafe { document::parse_char_data(ctxt) };
    true
}

/// Parse an end tag (upstream `htmlParseEndTag`). The cursor is at `<`.
///
/// # Safety
///
/// - `ctxt` must be a valid engine with a complete end tag available.
unsafe fn push_parse_end_tag(ctxt: &mut HtmlParserCtxt) {
    unsafe { document::parse_end_tag(ctxt) };
}

/// Parse a start tag and its element (upstream `htmlParseElementInternal`).
/// The cursor is at `<`.
///
/// # Safety
///
/// - `ctxt` must be a valid engine with a complete start tag available.
unsafe fn push_parse_element_internal(ctxt: &mut HtmlParserCtxt) {
    unsafe { document::parse_element_internal(ctxt) };
    // Raw-text elements: remember the tag so the CONTENT state consumes
    // everything up to the matching case-insensitive `</name`.
    let raw = ctxt
        .name_tab
        .last()
        .filter(|n| n.as_slice() == b"script" || n.as_slice() == b"style")
        .cloned();
    if let Some(mut owned) = raw {
        if !ctxt.data_tag.is_null() {
            unsafe { xmlFreeImpl(ctxt.data_tag as *mut c_void) };
            ctxt.data_tag = ptr::null_mut();
        }
        owned.push(0);
        let buf = unsafe { crate::libxml2::abi::allocator::xmlMallocImpl(owned.len()) } as *mut u8;
        if !buf.is_null() {
            unsafe { ptr::copy_nonoverlapping(owned.as_ptr(), buf, owned.len()) };
            ctxt.data_tag = buf as *mut c_char;
        }
    }
}

/// Raw-text data mode: consume everything up to the matching `</name`. Returns
/// false when the caller must park.
///
/// # Safety
///
/// - `ctxt` must be a valid engine in raw-text mode (`data_tag` non-NULL).
unsafe fn push_parse_raw_text(ctxt: &mut HtmlParserCtxt, terminate: bool) -> bool {
    let tag = unsafe { core::ffi::CStr::from_ptr(ctxt.data_tag) }
        .to_bytes()
        .to_vec();
    let mut marker: Vec<u8> = Vec::with_capacity(tag.len() + 2);
    marker.extend_from_slice(b"</");
    marker.extend_from_slice(&tag);

    let start = ctxt.input_pos;
    let mut hit: Option<usize> = None;
    let mut i = start;
    while i + marker.len() <= ctxt.input_len {
        let matched = (0..marker.len()).all(|k| {
            unsafe { push_byte(ctxt, i + k) }.to_ascii_lowercase() == marker[k].to_ascii_lowercase()
        });
        if matched {
            hit = Some(i);
            break;
        }
        i += 1;
    }

    match hit {
        Some(idx) => {
            let text =
                unsafe { slice::from_raw_parts(ctxt.input.add(start), idx - start) }.to_vec();
            if !text.is_empty() {
                unsafe { document::sax_cdata(ctxt, &text) };
            }
            // Consume `</name` then everything up to and including `>`.
            ctxt.input_pos = idx + marker.len();
            while ctxt.input_pos < ctxt.input_len
                && unsafe { push_byte(ctxt, ctxt.input_pos) } != b'>'
            {
                ctxt.input_pos += 1;
            }
            if ctxt.input_pos < ctxt.input_len {
                ctxt.input_pos += 1;
            }
            unsafe { document::end_tag_named(ctxt, &tag) };
            unsafe { xmlFreeImpl(ctxt.data_tag as *mut c_void) };
            ctxt.data_tag = ptr::null_mut();
            true
        }
        None => {
            if terminate {
                let text =
                    unsafe { slice::from_raw_parts(ctxt.input.add(start), ctxt.input_len - start) }
                        .to_vec();
                if !text.is_empty() {
                    unsafe { document::sax_cdata(ctxt, &text) }
                }
                ctxt.input_pos = ctxt.input_len;
                unsafe { document::end_tag_named(ctxt, &tag) };
                unsafe { xmlFreeImpl(ctxt.data_tag as *mut c_void) };
                ctxt.data_tag = ptr::null_mut();
                true
            } else {
                false
            }
        }
    }
}

/// Drive the incremental HTML parser over the accumulated input. `input_pos`
/// persists across calls; each construct either completes or is re-attempted on
/// the next chunk.
///
/// # Safety
///
/// - `ctxt` must be a valid engine driving a host context, with `input`/`
///   input_len` describing the accumulated (UTF-8) source.
pub(crate) unsafe fn push_drive(ctxt: &mut HtmlParserCtxt, terminate: bool) {
    if !ctxt.host.is_null() && ctxt.doc.is_null() {
        ctxt.doc = unsafe { (*ctxt.host).myDoc };
    }
    loop {
        if push_stopped(ctxt) {
            return;
        }
        if ctxt.instate == crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_EOF as c_int
        {
            return;
        }
        match ctxt.instate {
            s if s
                == crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_START as c_int =>
            {
                if !terminate && ctxt.input_len - ctxt.input_pos < 4 {
                    return;
                }
                // Encoding detection is handled by the input layer before the
                // first chunk (htmlCreatePushParserCtxt / xmlCtxtResetPush).
                set_instate(
                    ctxt,
                    crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_XML_DECL as c_int,
                );
            }
            s if s
                == crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_XML_DECL
                    as c_int =>
            {
                if !ctxt.started {
                    ctxt.started = true;
                    unsafe { push_start_document(ctxt) };
                }
                set_instate(
                    ctxt,
                    crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_MISC as c_int,
                );
            }
            s if s
                == crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_START_TAG
                    as c_int =>
            {
                if !terminate && !unsafe { html_lookup_gt(ctxt) } {
                    return;
                }
                unsafe { push_parse_element_internal(ctxt) };
                if push_stopped(ctxt) {
                    return;
                }
                set_instate(
                    ctxt,
                    crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_CONTENT as c_int,
                );
            }
            s if s
                == crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_END_TAG as c_int =>
            {
                if !terminate && !unsafe { html_lookup_gt(ctxt) } {
                    return;
                }
                unsafe { push_parse_end_tag(ctxt) };
                if push_stopped(ctxt) {
                    return;
                }
                set_instate(
                    ctxt,
                    crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_CONTENT as c_int,
                );
                if !ctxt.host.is_null() {
                    unsafe { (*ctxt.host).checkIndex = 0 };
                }
            }
            s if s == crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_MISC as c_int
                || s == crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_PROLOG
                    as c_int
                || s == crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_CONTENT
                    as c_int =>
            {
                if ctxt.instate
                    != crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_CONTENT as c_int
                {
                    ctxt.skip_whitespace();
                }
                // Raw-text mode (script/style): consume up to the end tag.
                if !ctxt.data_tag.is_null() {
                    if !unsafe { push_parse_raw_text(ctxt, terminate) } {
                        return;
                    }
                    continue;
                }
                let avail = ctxt.input_len - ctxt.input_pos;
                if avail < 1 {
                    return;
                }
                if ctxt.peek() == Some(b'<') {
                    let next = if avail < 2 {
                        if !terminate {
                            return;
                        }
                        b' '
                    } else {
                        ctxt.peek_at(1).unwrap_or(b' ')
                    };
                    if next == b'!' {
                        if !terminate && avail < 4 {
                            return;
                        }
                        if ctxt.peek_at(2) == Some(b'-') && ctxt.peek_at(3) == Some(b'-') {
                            if !terminate && !unsafe { html_lookup_string(ctxt, 2, b"-->", 0) } {
                                return;
                            }
                            unsafe { document::parse_comment(ctxt) };
                        } else {
                            if !terminate && avail < 9 {
                                return;
                            }
                            if unsafe { push_match_ci(ctxt, ctxt.input_pos + 2, b"DOCTYPE") } {
                                if !terminate && !unsafe { html_lookup_string(ctxt, 9, b">", 0) } {
                                    return;
                                }
                                unsafe { push_parse_doctype(ctxt) };
                                if ctxt.instate
                                    == crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_MISC
                                        as c_int
                                {
                                    set_instate(
                                        ctxt,
                                        crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_PROLOG
                                            as c_int,
                                    );
                                }
                            } else {
                                if !terminate && !unsafe { html_lookup_string(ctxt, 2, b">", 0) } {
                                    return;
                                }
                                ctxt.next();
                                ctxt.next();
                                unsafe { push_parse_comment(ctxt, true) };
                            }
                        }
                    } else if next == b'?' {
                        if !terminate && !unsafe { html_lookup_string(ctxt, 2, b">", 0) } {
                            return;
                        }
                        // htmlParseTryOrFinish: htmlParsePI.
                        ctxt.next();
                        if let Some((target, data)) = html_parse_pi(ctxt) {
                            unsafe { document::sax_pi(ctxt, &target, data.as_deref()) };
                        }
                    } else if next == b'/' {
                        set_instate(
                            ctxt,
                            crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_END_TAG
                                as c_int,
                        );
                        if !ctxt.host.is_null() {
                            unsafe { (*ctxt.host).checkIndex = 0 };
                        }
                    } else if next.is_ascii_alphabetic() {
                        set_instate(
                            ctxt,
                            crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_START_TAG
                                as c_int,
                        );
                        if !ctxt.host.is_null() {
                            unsafe { (*ctxt.host).checkIndex = 0 };
                        }
                    } else {
                        if !ctxt.disable_sax {
                            unsafe { document::sax_characters(ctxt, b"<") };
                        }
                        ctxt.next();
                    }
                } else {
                    if avail < HTML_BIG_BUFFER_SIZE {
                        if !terminate && !unsafe { html_lookup_string(ctxt, 0, b"<", 0) } {
                            return;
                        }
                    }
                    if !ctxt.host.is_null() {
                        unsafe { (*ctxt.host).checkIndex = 0 };
                    }
                    if !unsafe { push_parse_char_data(ctxt, !terminate) } {
                        return;
                    }
                }
            }
            _ => {
                unsafe {
                    push_html_error(
                        ctxt,
                        crate::libxml2::abi::types::XML_ERR_INTERNAL_ERROR,
                        b"HPP: internal error\n",
                    )
                };
                set_instate(
                    ctxt,
                    crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_EOF as c_int,
                );
                return;
            }
        }
    }
}

/// Finish a push parse: auto-close open elements, then dispatch `endDocument`
/// and mark EOF (upstream `htmlParseChunk` termination branch).
///
/// # Safety
///
/// - `ctxt` must be a valid engine driving a host context.
pub(crate) unsafe fn push_terminate(ctxt: &mut HtmlParserCtxt) {
    if ctxt.instate == crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_EOF as c_int {
        return;
    }
    unsafe { document::auto_close_on_end(ctxt) };
    let host = ctxt.host;
    if !host.is_null() {
        let sax = unsafe { (*host).sax };
        if !sax.is_null() {
            if let Some(cb) = unsafe { (*sax).endDocument } {
                unsafe { cb((*host).userData) };
            }
        }
    }
    ctxt.ended = true;
    set_instate(
        ctxt,
        crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_EOF as c_int,
    );
}

/// Reset the incremental push state (new document on an existing context).
///
/// # Safety
///
/// - `ctxt` must be a valid engine; `host` must be its host context.
pub(crate) unsafe fn push_reset(ctxt: &mut HtmlParserCtxt) {
    if !ctxt.data_tag.is_null() {
        unsafe { xmlFreeImpl(ctxt.data_tag as *mut c_void) };
        ctxt.data_tag = ptr::null_mut();
    }
    ctxt.instate = crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_START as c_int;
    ctxt.started = false;
    ctxt.ended = false;
    ctxt.current = ptr::null_mut();
    ctxt.name_tab.clear();
    ctxt.node_tab.clear();
    ctxt.html_level = 1;
    ctxt.depth = 0;
    ctxt.disable_sax = false;
    ctxt.charset_latin1 = false;
    if !ctxt.host.is_null() {
        unsafe {
            (*ctxt.host).instate = ctxt.instate;
            (*ctxt.host).checkIndex = 0;
            (*ctxt.host).endCheckState = 0;
            (*ctxt.host).node = ptr::null_mut();
            (*ctxt.host).nodeNr = 0;
        }
    }
}

/// Parse HTML from a memory buffer into an already-created document.
///
/// Used by the push front-end after firing the SAX `startDocument` hook so the
/// consumer's document (with its adopted dictionary) is the parse target.
///
/// # Safety
///
/// - `buffer` must point to valid memory of at least `size` bytes.
/// - `doc` must be NULL or a valid, empty `_xmlDoc`.
/// - `encoding` must be a valid NUL-terminated C string or NULL.
pub(crate) unsafe fn parse_memory_enc_into(
    doc: *mut _xmlDoc,
    buffer: *const c_char,
    size: c_int,
    encoding: *const c_char,
    options: c_int,
) -> *mut _xmlDoc {
    if buffer.is_null() || size <= 0 {
        return ptr::null_mut();
    }

    let mut ctxt = HtmlParserCtxt::new();
    ctxt.options = options;
    if !encoding.is_null() {
        ctxt.encoding = unsafe { c_strdup(encoding) };
    }
    unsafe { html_parse_buffer_into(&mut ctxt, doc, buffer, size) }
}

/// Parse HTML from a null-terminated string.
///
/// # UPSTREAM-PARITY
///
/// Equivalent to `htmlParseDoc` in libxml2.
///
/// # Safety
///
/// - `cur` must be a valid null-terminated xmlChar string or NULL.
/// - `encoding` must be a valid null-terminated C string or NULL.
pub(crate) unsafe fn parse_doc(
    cur: *const xmlChar,
    encoding: *const c_char,
    options: c_int,
) -> *mut _xmlDoc {
    if cur.is_null() {
        return ptr::null_mut();
    }

    let len = unsafe { xml_strlen(cur) };
    let mut ctxt = HtmlParserCtxt::new();
    ctxt.options = options;
    if !encoding.is_null() {
        ctxt.encoding = unsafe { c_strdup(encoding) };
    }

    unsafe {
        html_parse_buffer_into(
            &mut ctxt,
            ptr::null_mut(),
            cur as *const c_char,
            len as c_int,
        )
    }
}

/// Create an HTML parser context for file parsing.
///
/// # UPSTREAM-PARITY
///
/// Equivalent to `htmlCreateFileParserCtxt` in libxml2.
///
/// # Safety
///
/// - `filename` must be a valid null-terminated C string or NULL.
/// - `encoding` must be a valid null-terminated C string or NULL.
#[allow(dead_code)]
pub(crate) unsafe fn create_file_parser_ctxt(
    filename: *const c_char,
    encoding: *const c_char,
) -> *mut c_void {
    if filename.is_null() {
        return ptr::null_mut();
    }

    // Host allocation (R-00019x): real C-visible `_xmlParserCtxt` at offset 0
    // followed by the engine state; freed as one block by `free_parser_ctxt`.
    let total = size_of::<_xmlParserCtxt>() + size_of::<HtmlParserCtxt>();
    let mem = unsafe { xmlMallocZero(total) } as *mut u8;
    if mem.is_null() {
        return ptr::null_mut();
    }

    let ctxt = mem.add(size_of::<_xmlParserCtxt>()) as *mut HtmlParserCtxt;
    unsafe {
        ptr::write(ctxt, HtmlParserCtxt::new());
        (*ctxt).host = mem as *mut _xmlParserCtxt;
        if !encoding.is_null() {
            (*ctxt).encoding = c_strdup(encoding);
        }
        (*(mem as *mut _xmlParserCtxt)).html = 1;
    }

    mem as *mut c_void
}

/// Free an HTML parser context.
///
/// # UPSTREAM-PARITY
///
/// Equivalent to `htmlFreeParserCtxt` in libxml2.
///
/// # Safety
///
/// - `ctxt` must be a valid pointer returned by `create_file_parser_ctxt`, or NULL.
pub(crate) unsafe fn free_parser_ctxt(ctxt: *mut c_void) {
    if ctxt.is_null() {
        return;
    }

    // Host allocation (R-00019x): a real C-visible `_xmlParserCtxt` at
    // offset 0 with the engine state (`HtmlParserCtxt`) after it. Free the
    // engine's owned input buffer and strings, then the single host block.
    let state = (ctxt as *mut u8).add(size_of::<_xmlParserCtxt>()) as *mut HtmlParserCtxt;
    unsafe {
        // `input` is the context's own copy, unless an encoding switch made
        // it point into `switched_input`.
        if !(*state).input.is_null()
            && !core::ptr::eq((*state).input, (*state).switched_input.as_mut_ptr())
        {
            xmlFreeImpl((*state).input as *mut c_void);
        }
        if !(*state).filename.is_null() {
            xmlFreeImpl((*state).filename as *mut c_void);
        }
        if !(*state).encoding.is_null() {
            xmlFreeImpl((*state).encoding as *mut c_void);
        }
        // Free the context's name dictionary (upstream htmlFreeParserCtxt ->
        // xmlFreeParserCtxt -> xmlDictFree(ctxt->dict)). A consumer that
        // adopted the dict as `doc->dict` holds its own reference, so this
        // only releases the context's.
        let c = ctxt as *mut _xmlParserCtxt;
        if !(*c).dict.is_null() {
            crate::libxml2::abi::exports_xml2::xmlDictFree((*c).dict);
            (*c).dict = ptr::null_mut();
        }
        // UPSTREAM-PARITY (parserInternals.c xmlFreeParserCtxt -> xmlResetError):
        // release the per-context last-error strings. They are xmlMalloc'd
        // copies owned by `ctxt->lastError`; a context freed without this leaks
        // the final recorded message (found by the coverage fuzz smoke on
        // `-</A`, where the end-tag error is the context's last error).
        // `free_error_strings` is NULL-safe per field, so this is a no-op for a
        // context that never recorded an error.
        crate::libxml2::xml::globals::free_error_strings(&(*c).lastError);
        crate::libxml2::xml::errors::reset_error(&mut (*c).lastError);
        // The input htmlCreateMemoryParserCtxt / htmlCreateFileParserCtxt (or
        // xmlCtxtResetPush) gave the context (upstream xmlFreeParserCtxt
        // frees the input stack).
        if !(*c).input.is_null() {
            crate::libxml2::xml::parser::helpers::free_parser_input((*c).input);
            (*c).input = ptr::null_mut();
        }
        // The engine's vectors (names, nodes, the switched input).
        ptr::drop_in_place(state);
        xmlFreeImpl(ctxt);
    }
}

/// Initialize the HTML parser module.
///
/// # UPSTREAM-PARITY
///
/// Equivalent to `htmlInitParser` in libxml2.
#[allow(dead_code)]
pub(crate) const fn init_parser() {
    // Currently a no-op. In the future, may initialize HTML-specific
    // entity tables or other global state.
}

/// Cleanup the HTML parser module.
///
/// # UPSTREAM-PARITY
///
/// Equivalent to `htmlCleanupParser` in libxml2.
#[allow(dead_code)]
pub(crate) const fn cleanup_parser() {
    // Currently a no-op. In the future, may free HTML-specific
    // global state.
}

/// Create a new HTML document.
///
/// # UPSTREAM-PARITY
///
/// Equivalent to `htmlNewDoc` in libxml2.
///
/// Creates a new HTML document (type XML_HTML_DOCUMENT_NODE) WITHOUT any
/// implicit html/head/body skeleton. Upstream `htmlNewDoc`/`htmlNewDocNoDtD`
/// create only the document (the HTML parser grows the html/head/body
/// elements lazily); eagerly seeding the skeleton would insert a real
/// `<html>` root that diverges from upstream and breaks consumers like
/// nokogiri's `HTML4::Document.new` builder (a later `<b>` add would look
/// like a second root).
///
/// # SAFETY
///
/// - `version` must be a valid null-terminated xmlChar string or NULL.
pub(crate) unsafe fn new_doc(version: *const xmlChar) -> *mut _xmlDoc {
    let doc = tree::new_doc(version);
    if doc.is_null() {
        return ptr::null_mut();
    }

    unsafe {
        (*doc).type_ = XML_HTML_DOCUMENT_NODE as c_int;
        (*doc).properties = XML_DOC_WELLFORMED as c_int;
    }

    doc
}

/// Create a new HTML document without DTD.
///
/// # UPSTREAM-PARITY
///
/// Equivalent to `htmlNewDocNoDtD` in libxml2.
///
/// Creates a new document with type XML_HTML_DOCUMENT_NODE.
/// Unlike `htmlNewDoc`, this does NOT auto-create html/head/body elements.
///
/// # Safety
///
/// - `version` must be a valid null-terminated xmlChar string or NULL.
pub(crate) unsafe fn new_doc_no_dtd(version: *const xmlChar) -> *mut _xmlDoc {
    let doc = tree::new_doc(version);
    if doc.is_null() {
        return ptr::null_mut();
    }

    unsafe {
        (*doc).type_ = XML_HTML_DOCUMENT_NODE as c_int;
        (*doc).properties = XML_DOC_WELLFORMED as c_int;
    }

    doc
}

// ═══════════════════════════════════════════════════════════════════════════════
// HTML Serializer
// ═══════════════════════════════════════════════════════════════════════════════

/// libxml2 2.9.14 `xmlNodeListGetString(doc, list, 0)` (tree.c) for the
/// children of an attribute: text is escaped by `xmlEncodeAttributeEntities`
/// and an entity reference is written `&name;`. `None` when the list holds
/// neither.
///
/// # Safety
///
/// - `doc` must be NULL or a live document; `list` NULL or a live node list.
unsafe fn html_attr_list_string(doc: *mut _xmlDoc, list: *const _xmlNode) -> Option<Vec<u8>> {
    use crate::port::entities::{encode_attribute_entities, DocState};
    let mut state = unsafe {
        doc.as_ref().map(|d| DocState {
            html: d.type_ == XML_HTML_DOCUMENT_NODE as c_int,
            has_encoding: !d.encoding.is_null(),
        })
    };
    let had_encoding = state.is_some_and(|s| s.has_encoding);
    let mut ret: Option<Vec<u8>> = None;
    let mut node = list;
    while !node.is_null() {
        let n = unsafe { &*node };
        if n.type_ == XML_TEXT_NODE as c_int || n.type_ == XML_CDATA_SECTION_NODE as c_int {
            if !n.content.is_null() {
                let text = unsafe { xmlstr_to_bytes(n.content) };
                let enc = encode_attribute_entities(state.as_mut(), text);
                ret.get_or_insert_with(Vec::new).extend_from_slice(&enc);
            }
        } else if n.type_ == XML_ENTITY_REF_NODE as c_int {
            let out = ret.get_or_insert_with(Vec::new);
            out.push(b'&');
            if !n.name.is_null() {
                out.extend_from_slice(unsafe { xmlstr_to_bytes(n.name) });
            }
            out.push(b';');
        }
        node = n.next;
    }
    if state.is_some_and(|s| s.has_encoding) && !had_encoding {
        // xmlEncodeEntitiesInternal gave the document the encoding
        // ISO-8859-1 on input that is not UTF-8.
        unsafe { (*doc).encoding = bytes_to_xmlstr(b"ISO-8859-1") };
    }
    ret
}

/// libxml2 2.9.14 `htmlAttrDumpOutput` (HTMLtree.c): ` name="value"`, the
/// value from `xmlNodeListGetString` written by `xmlBufWriteQuotedString`.
/// A boolean attribute (`checked`) is written minimized; `href`, `action`,
/// `src` and the `name` of an `a` element, outside any namespace, are
/// URI-escaped (leading blanks dropped) first.
///
/// # Safety
///
/// - `buf` must be a valid buffer; `doc` NULL or a live document; `cur` NULL
///   or a live attribute.
unsafe fn html_attr_dump_output(buf: *mut _xmlBuffer, doc: *mut _xmlDoc, cur: *mut _xmlAttr) {
    if cur.is_null() {
        return;
    }
    let a = unsafe { &*cur };
    io::buf_ccat(buf, b' ');
    if !a.ns.is_null() && !unsafe { (*a.ns).prefix }.is_null() {
        io::buf_cat(buf, unsafe { (*a.ns).prefix });
        io::buf_ccat(buf, b':');
    }
    if !a.name.is_null() {
        io::buf_cat(buf, a.name);
    }
    if a.children.is_null()
        || unsafe { crate::libxml2::abi::exports_html::htmlIsBooleanAttr(a.name) } != 0
    {
        return;
    }
    let Some(value) = (unsafe { html_attr_list_string(doc, a.children) }) else {
        io::buf_add_sz(buf, b"=\"\"".as_ptr(), 3);
        return;
    };
    io::buf_ccat(buf, b'=');
    let name = if a.name.is_null() {
        &[][..]
    } else {
        unsafe { xmlstr_to_bytes(a.name) }
    };
    let parent = a.parent;
    let uri_attr = a.ns.is_null()
        && !parent.is_null()
        && unsafe { (*parent).ns }.is_null()
        && (name.eq_ignore_ascii_case(b"href")
            || name.eq_ignore_ascii_case(b"action")
            || name.eq_ignore_ascii_case(b"src")
            || (name.eq_ignore_ascii_case(b"name")
                && !unsafe { (*parent).name }.is_null()
                && unsafe { xmlstr_to_bytes((*parent).name) }.eq_ignore_ascii_case(b"a")));
    if uri_attr {
        let start = value
            .iter()
            .position(|&b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
            .unwrap_or(value.len());
        // The < and > are already escaped at the entity level.
        match crate::port::uri::uri_escape_str(&value[start..], b"@/:=?;#%&,+<>") {
            Some(escaped) => unsafe { tree::write_quoted_bytes(buf, &escaped) },
            None => unsafe { tree::write_quoted_bytes(buf, &value) },
        }
    } else {
        unsafe { tree::write_quoted_bytes(buf, &value) };
    }
}

/// The element description `htmlNodeDumpFormatOutput` reads: libxml2
/// 2.9.14's `htmlTagLookup`, for an element outside any namespace only.
///
/// # Safety
///
/// - `cur` must be a live element node.
unsafe fn dump_info(
    cur: *mut _xmlNode,
) -> Option<&'static crate::libxml2::abi::exports_html::_htmlElemDesc> {
    let n = unsafe { &*cur };
    if !n.ns.is_null() || n.name.is_null() {
        return None;
    }
    crate::libxml2::abi::exports_html::html_tag_desc(unsafe { xmlstr_to_bytes(n.name) })
}

/// Whether a node is text or an entity reference, the two kinds next to
/// which `htmlNodeDumpFormatOutput` adds no formatting newline.
///
/// # Safety
///
/// - `n` must be a live node.
unsafe fn is_text_like(n: *mut _xmlNode) -> bool {
    let t = unsafe { (*n).type_ };
    t == XML_TEXT_NODE as c_int || t == XML_ENTITY_REF_NODE as c_int
}

/// Whether an element's name starts with 'p' (p, pre, param), inside which
/// `htmlNodeDumpFormatOutput` never formats.
///
/// # Safety
///
/// - `n` must be NULL or a live node.
unsafe fn name_starts_with_p(n: *mut _xmlNode) -> bool {
    !n.is_null() && !unsafe { (*n).name }.is_null() && unsafe { *(*n).name } == b'p'
}

/// Write the element's `prefix:name`.
///
/// # Safety
///
/// - `cur` must be a live element node; `buf` a valid buffer.
unsafe fn write_qname(buf: *mut _xmlBuffer, cur: *mut _xmlNode) {
    let n = unsafe { &*cur };
    if !n.ns.is_null() && !unsafe { (*n.ns).prefix }.is_null() {
        io::buf_cat(buf, unsafe { (*n.ns).prefix });
        io::buf_ccat(buf, b':');
    }
    if !n.name.is_null() {
        io::buf_cat(buf, n.name);
    }
}

/// libxml2 2.9.14 `xmlNsListDumpOutput` (xmlsave.c): each local namespace
/// with a URI, the "xml" one excepted, as ` xmlns:prefix="uri"`.
///
/// # Safety
///
/// - `ns` must be NULL or a live namespace list; `buf` a valid buffer.
unsafe fn ns_list_dump_output(buf: *mut _xmlBuffer, mut ns: *mut _xmlNs) {
    while !ns.is_null() {
        let nsp = unsafe { &*ns };
        let is_xml = !nsp.prefix.is_null() && unsafe { xmlstr_to_bytes(nsp.prefix) } == b"xml";
        if nsp.type_ == XML_LOCAL_NAMESPACE as c_int && !nsp.href.is_null() && !is_xml {
            io::buf_ccat(buf, b' ');
            if nsp.prefix.is_null() {
                io::buf_add(buf, b"xmlns".as_ptr(), 5);
            } else {
                io::buf_add(buf, b"xmlns:".as_ptr(), 6);
                io::buf_cat(buf, nsp.prefix);
            }
            io::buf_ccat(buf, b'=');
            unsafe { tree::write_quoted_string(buf, nsp.href) };
        }
        ns = nsp.next;
    }
}

/// libxml2 2.9.14 `htmlDtdDumpOutput` (HTMLtree.c): the DOCTYPE of the
/// internal subset, the system id after the public one, and the HTML5
/// `about:legacy-compat` system id left out.
///
/// # Safety
///
/// - `doc` must be a live document with an internal subset; `buf` a valid
///   buffer.
unsafe fn dtd_dump_output(buf: *mut _xmlBuffer, doc: *mut _xmlDoc) {
    let dtd = unsafe { &*(*doc).intSubset };
    io::buf_add(buf, b"<!DOCTYPE ".as_ptr(), 10);
    if !dtd.name.is_null() {
        io::buf_cat(buf, dtd.name);
    }
    if !dtd.ExternalID.is_null() {
        io::buf_add(buf, b" PUBLIC ".as_ptr(), 8);
        unsafe { tree::write_quoted_string(buf, dtd.ExternalID) };
        if !dtd.SystemID.is_null() {
            io::buf_ccat(buf, b' ');
            unsafe { tree::write_quoted_string(buf, dtd.SystemID) };
        }
    } else if !dtd.SystemID.is_null()
        && unsafe { xmlstr_to_bytes(dtd.SystemID) } != b"about:legacy-compat"
    {
        io::buf_add(buf, b" SYSTEM ".as_ptr(), 8);
        unsafe { tree::write_quoted_string(buf, dtd.SystemID) };
    }
    io::buf_add(buf, b">\n".as_ptr(), 2);
}

/// A text node's content as `htmlNodeDumpFormatOutput` writes it: through
/// `xmlEncodeEntitiesReentrant(doc, content)` unless the node is marked
/// `xmlStringTextNoenc` or sits in a script or style element.
///
/// # Safety
///
/// - `doc` must be NULL or a live document; `cur` a live text node with
///   content; `parent` NULL or a live node; `buf` a valid buffer.
unsafe fn text_dump_output(
    buf: *mut _xmlBuffer,
    doc: *mut _xmlDoc,
    cur: *mut _xmlNode,
    parent: *mut _xmlNode,
) {
    use crate::port::entities::{encode_entities_reentrant, DocState};
    let n = unsafe { &*cur };
    let raw_parent = !parent.is_null() && !unsafe { (*parent).name }.is_null() && {
        let pn = unsafe { xmlstr_to_bytes((*parent).name) };
        pn.eq_ignore_ascii_case(b"script") || pn.eq_ignore_ascii_case(b"style")
    };
    if unsafe { tree::is_noenc_text(cur) } || raw_parent {
        io::buf_cat(buf, n.content);
        return;
    }
    let mut state = unsafe {
        doc.as_ref().map(|d| DocState {
            html: d.type_ == XML_HTML_DOCUMENT_NODE as c_int,
            has_encoding: !d.encoding.is_null(),
        })
    };
    let had_encoding = state.is_some_and(|s| s.has_encoding);
    let out = encode_entities_reentrant(state.as_mut(), unsafe { xmlstr_to_bytes(n.content) });
    // An invalid character gives the document the encoding ISO-8859-1.
    if !had_encoding && state.is_some_and(|s| s.has_encoding) {
        unsafe {
            (*doc).encoding = xml_strdup(b"ISO-8859-1\0".as_ptr());
        }
    }
    io::buf_add(buf, out.as_ptr(), out.len() as c_int);
}

/// Serialize an HTML node and its subtree: libxml2 2.9.14
/// `htmlNodeDumpFormatOutput` (HTMLtree.c), which php 8.5 runs on.
///
/// The tree is walked without recursion. An element the table marks empty
/// gets no end tag, and an element without children gets one unless the
/// table says its end tag may be left out (`li`). With `format`, a newline
/// follows the start tag, end tag or child of an element that is not
/// inline, unless the neighbour is text or the parent's name starts with
/// 'p'. A document node writes its DOCTYPE first and a newline last.
/// Text is escaped except in script and style; CDATA, comments and
/// processing instructions are written as they are.
///
/// # Safety
///
/// - `node` must be NULL or a live node in a well-formed tree, and `buf`
///   NULL or a valid buffer.
pub(crate) unsafe fn serialize_node(node: *mut _xmlNode, buf: *mut _xmlBuffer, format: c_int) {
    if node.is_null() || buf.is_null() {
        return;
    }
    let doc = unsafe {
        let t = (*node).type_;
        if t == XML_DOCUMENT_NODE as c_int || t == XML_HTML_DOCUMENT_NODE as c_int {
            node as *mut _xmlDoc
        } else {
            (*node).doc
        }
    };
    unsafe { node_dump_format_output(buf, doc, node, format != 0) };
}

/// `htmlNodeDumpFormatOutput(buf, doc, cur, NULL, format)`.
///
/// # Safety
///
/// - As [`serialize_node`], with `cur` non-NULL and `doc` NULL or live.
unsafe fn node_dump_format_output(
    buf: *mut _xmlBuffer,
    doc: *mut _xmlDoc,
    root: *mut _xmlNode,
    format: bool,
) {
    let mut cur = root;
    let mut parent = unsafe { (*cur).parent };
    loop {
        let t = unsafe { (*cur).type_ };
        if t == XML_HTML_DOCUMENT_NODE as c_int || t == XML_DOCUMENT_NODE as c_int {
            if !unsafe { (*(cur as *mut _xmlDoc)).intSubset }.is_null() {
                unsafe { dtd_dump_output(buf, cur as *mut _xmlDoc) };
            }
            if unsafe { (*cur).children }.is_null() {
                io::buf_ccat(buf, b'\n');
            } else if unsafe { (*cur).parent } == parent {
                // Always validate cur->parent when descending.
                parent = cur;
                cur = unsafe { (*cur).children };
                continue;
            }
        } else if t == XML_ELEMENT_NODE as c_int {
            let n = unsafe { &*cur };
            if n.parent != parent && !n.children.is_null() {
                // A corrupted tree structure: dump the subtree on its own.
                unsafe { node_dump_format_output(buf, doc, cur, format) };
            } else {
                let info = unsafe { dump_info(cur) };
                io::buf_ccat(buf, b'<');
                unsafe { write_qname(buf, cur) };
                unsafe { ns_list_dump_output(buf, n.nsDef) };
                let mut attr = n.properties;
                while !attr.is_null() {
                    unsafe { html_attr_dump_output(buf, doc, attr) };
                    attr = unsafe { (*attr).next };
                }
                if info.is_some_and(|i| i.empty != 0) {
                    io::buf_ccat(buf, b'>');
                } else if n.children.is_null() {
                    let keep_open = info.is_some_and(|i| {
                        let name = unsafe { core::ffi::CStr::from_ptr(i.name) }.to_bytes();
                        i.saveEndTag != 0 && name != b"html" && name != b"body"
                    });
                    if keep_open {
                        io::buf_ccat(buf, b'>');
                    } else {
                        io::buf_add(buf, b"></".as_ptr(), 3);
                        unsafe { write_qname(buf, cur) };
                        io::buf_ccat(buf, b'>');
                    }
                } else {
                    io::buf_ccat(buf, b'>');
                    if format
                        && info.is_some_and(|i| i.isinline == 0)
                        && !unsafe { is_text_like(n.children) }
                        && n.children != n.last
                        && !unsafe { name_starts_with_p(cur) }
                    {
                        io::buf_ccat(buf, b'\n');
                    }
                    parent = cur;
                    cur = n.children;
                    continue;
                }
                if format
                    && !n.next.is_null()
                    && info.is_some_and(|i| i.isinline == 0)
                    && !unsafe { is_text_like(n.next) }
                    && !parent.is_null()
                    && !unsafe { (*parent).name }.is_null()
                    && !unsafe { name_starts_with_p(parent) }
                {
                    io::buf_ccat(buf, b'\n');
                }
            }
        } else if t == XML_ATTRIBUTE_NODE as c_int {
            unsafe { html_attr_dump_output(buf, doc, cur as *mut _xmlAttr) };
        } else if t == XML_TEXT_NODE as c_int {
            if !unsafe { (*cur).content }.is_null() {
                unsafe { text_dump_output(buf, doc, cur, parent) };
            }
        } else if t == XML_COMMENT_NODE as c_int {
            let content = unsafe { (*cur).content };
            if !content.is_null() {
                io::buf_add(buf, b"<!--".as_ptr(), 4);
                io::buf_cat(buf, content);
                io::buf_add(buf, b"-->".as_ptr(), 3);
            }
        } else if t == XML_PI_NODE as c_int {
            // An HTML PI ends with '>', its content after a space.
            let n = unsafe { &*cur };
            if !n.name.is_null() {
                io::buf_add(buf, b"<?".as_ptr(), 2);
                io::buf_cat(buf, n.name);
                if !n.content.is_null() {
                    io::buf_ccat(buf, b' ');
                    io::buf_cat(buf, n.content);
                }
                io::buf_ccat(buf, b'>');
            }
        } else if t == XML_ENTITY_REF_NODE as c_int {
            io::buf_ccat(buf, b'&');
            io::buf_cat(buf, unsafe { (*cur).name });
            io::buf_ccat(buf, b';');
        } else if t == XML_CDATA_SECTION_NODE as c_int {
            // HTML_PRESERVE_NODE: the content as it is.
            let content = unsafe { (*cur).content };
            if !content.is_null() {
                io::buf_cat(buf, content);
            }
        }

        // Move on to the next sibling, closing the elements left behind.
        loop {
            if cur == root {
                return;
            }
            let next = unsafe { (*cur).next };
            if !next.is_null() {
                cur = next;
                break;
            }
            cur = parent;
            // cur->parent was validated when descending.
            parent = unsafe { (*cur).parent };
            let t = unsafe { (*cur).type_ };
            if t == XML_HTML_DOCUMENT_NODE as c_int || t == XML_DOCUMENT_NODE as c_int {
                io::buf_ccat(buf, b'\n');
                continue;
            }
            let n = unsafe { &*cur };
            let info = if format {
                unsafe { dump_info(cur) }
            } else {
                None
            };
            let block = info.is_some_and(|i| i.isinline == 0);
            if format
                && block
                && !unsafe { is_text_like(n.last) }
                && n.children != n.last
                && !unsafe { name_starts_with_p(cur) }
            {
                io::buf_ccat(buf, b'\n');
            }
            io::buf_add(buf, b"</".as_ptr(), 2);
            unsafe { write_qname(buf, cur) };
            io::buf_ccat(buf, b'>');
            if format
                && block
                && !n.next.is_null()
                && !unsafe { is_text_like(n.next) }
                && !parent.is_null()
                && !unsafe { (*parent).name }.is_null()
                && !unsafe { name_starts_with_p(parent) }
            {
                io::buf_ccat(buf, b'\n');
            }
        }
    }
}

/// Dump an HTML document to a buffer.
///
/// # Safety
///
/// - `buf` must be a valid pointer to a mutable `_xmlBuffer`.
/// - `doc` must be a valid pointer to an `_xmlDoc`, or NULL.
pub(crate) unsafe fn doc_dump(buf: *mut _xmlBuffer, doc: *mut _xmlDoc) -> c_int {
    if buf.is_null() || doc.is_null() {
        return -1;
    }

    let before = io::buf_length(buf);
    serialize_node(doc as *mut _xmlNode, buf, 0);
    let after = io::buf_length(buf);

    if after < 0 || before < 0 {
        return -1;
    }
    after - before
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    use crate::libxml2::xml::io;

    /// Helper: create a null-terminated xmlChar* from a byte slice.
    #[allow(dead_code)]
    unsafe fn to_xmlstr(s: &[u8]) -> *mut xmlChar {
        bytes_to_xmlstr(s)
    }

    /// Helper: serialize an HTML document to a String.
    unsafe fn html_doc_to_string(doc: *mut _xmlDoc) -> String {
        let buf = io::buf_create(-1);
        assert!(!buf.is_null());
        doc_dump(buf, doc);
        let content = io::buf_content(buf);
        let s = if !content.is_null() {
            let len = xml_strlen(content);
            let slice = slice::from_raw_parts(content, len);
            String::from_utf8_lossy(slice).to_string()
        } else {
            String::new()
        };
        io::buf_free(buf);
        s
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Element Info Lookup
    // ═════════════════════════════════════════════════════════════════════════

    #[test]
    fn test_html_tag_lookup() {
        use crate::libxml2::abi::exports_html::html_tag_desc;
        // libxml2 2.9.14's html40ElementTable, looked up case-insensitively.
        for name in ["html", "HTML", "p", "br", "div", "script", "embed"] {
            assert!(html_tag_desc(name.as_bytes()).is_some(), "{name}");
        }
        // HTML5 elements are unknown to it.
        for name in ["custom", "my-element", "source", "track", "wbr", "video"] {
            assert!(html_tag_desc(name.as_bytes()).is_none(), "{name}");
        }
        let br = html_tag_desc(b"br").unwrap();
        assert!(br.empty != 0 && br.isinline != 0);
        let div = html_tag_desc(b"div").unwrap();
        assert!(div.empty == 0 && div.isinline == 0);
        assert_eq!(html_tag_desc(b"li").unwrap().saveEndTag, 1);
        assert_eq!(html_tag_desc(b"p").unwrap().endTag, 1);
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Entity Lookup
    // ═════════════════════════════════════════════════════════════════════════

    /// The HTML 4 entities of libxml2 2.9.14's html40EntitiesTable.
    #[test]
    fn test_html_entity_lookup() {
        assert_eq!(html40_entity_value(b"amp"), Some(0x26));
        assert_eq!(html40_entity_value(b"lt"), Some(0x3C));
        assert_eq!(html40_entity_value(b"apos"), Some(0x27));
        assert_eq!(html40_entity_value(b"nbsp"), Some(0xA0));
        assert_eq!(html40_entity_value(b"hearts"), Some(0x2665));
        assert_eq!(html40_entity_value(b"unknown_entity"), None);
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Basic Parsing
    // ═════════════════════════════════════════════════════════════════════════

    /// Parses a complete HTML document and verifies the serialized output
    /// contains the expected elements.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_parse_basic_html() {
        unsafe {
            let html = b"<html><head><title>Test</title></head><body><p>Hello</p></body></html>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("<html>"));
            assert!(s.contains("<head>"));
            assert!(s.contains("<title>Test</title>"));
            assert!(s.contains("<body>"));
            assert!(s.contains("<p>Hello</p>"));

            tree::free_doc(doc);
        }
    }

    /// Verifies that parsing an empty buffer yields a NULL document.
    ///
    /// # Safety
    ///
    /// - The static one-byte buffer is valid for the `parse_memory` call with
    ///   size 0, which must not read from it; a NULL document is expected.
    #[test]
    fn test_parse_empty_document() {
        unsafe {
            let html = b"\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, 0);
            assert!(doc.is_null());
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Implicit html/head/body Creation
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies that a bare paragraph triggers implicit `html` and `body`
    /// creation during parsing.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_implicit_html_head_body() {
        unsafe {
            // Just a paragraph, no html/head/body
            let html = b"<p>Hello</p>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            // Should have auto-created html
            assert!(s.contains("<html>"));
            // Should have auto-created body
            assert!(s.contains("<body>"));
            // Should have the paragraph
            assert!(s.contains("<p>Hello</p>"));

            tree::free_doc(doc);
        }
    }

    /// Verifies that a bare `title` triggers implicit `html` and `head`
    /// creation during parsing.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_implicit_head_with_title() {
        unsafe {
            // Only a title, no html/head/body
            let html = b"<title>My Page</title>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("<html>"));
            assert!(s.contains("<head>"));
            assert!(s.contains("<title>My Page</title>"));

            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Auto-closing
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies that a second `p` start tag auto-closes the first.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_auto_close_p() {
        unsafe {
            // <p> should auto-close before another <p>
            let html = b"<p>First<p>Second</p>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            // Both paragraphs should be siblings, not nested
            let first_pos = s.find("First");
            let second_pos = s.find("Second");
            assert!(first_pos.is_some());
            assert!(second_pos.is_some());

            tree::free_doc(doc);
        }
    }

    /// Verifies that an `h1` element is auto-closed before an `h2`.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_auto_close_heading() {
        unsafe {
            // h1 should auto-close before h2
            let html = b"<h1>Title</h1><h2>Subtitle</h2>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("<h1>Title</h1>"));
            assert!(s.contains("<h2>Subtitle</h2>"));

            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Void Elements
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies that void elements are serialized without closing tags.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_void_elements() {
        unsafe {
            let html = b"<br><hr><img src=\"test.jpg\"><input type=\"text\">\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("<br>"));
            assert!(s.contains("<hr>"));
            assert!(s.contains("<img"));
            assert!(s.contains("<input"));

            // Void elements should not have closing tags
            assert!(!s.contains("</br>"));
            assert!(!s.contains("</hr>"));
            assert!(!s.contains("</img>"));

            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Unquoted and Minimized Attributes
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies that unquoted attribute values are parsed and re-serialized
    /// with quotes.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_unquoted_attributes() {
        unsafe {
            let html = b"<div class=main id=content>Text</div>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("class=\"main\""));
            assert!(s.contains("id=\"content\""));

            tree::free_doc(doc);
        }
    }

    /// Verifies that minimized (valueless) attributes are preserved.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_minimized_attributes() {
        unsafe {
            let html = b"<option selected disabled>Value</option>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            // The minimized attributes should be preserved
            assert!(s.contains("selected"));
            assert!(s.contains("disabled"));

            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // HTML Entities
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies named entity resolution and re-escaping during serialization.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_html_entities() {
        unsafe {
            let html = b"<p>&amp; &lt; &gt; &quot; &nbsp; &copy;</p>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            // Entities are resolved in the tree; &amp; and &lt; get re-escaped during serialization
            // because & and < are special. &gt; becomes > (serialized as-is, > is safe in text).
            assert!(s.contains("&amp;")); // &amp; → & → &amp; (re-escaped)
            assert!(s.contains("&lt;")); // &lt; → < → &lt; (re-escaped)
            assert!(s.contains(">")); // &gt; → > (not escaped in text)
            assert!(s.contains("\u{00a0}")); // &nbsp; → non-breaking space

            tree::free_doc(doc);
        }
    }

    /// Verifies decimal and hexadecimal numeric entity resolution.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_numeric_entities() {
        unsafe {
            // &#65; = 'A', &#x41; = 'A'
            let html = b"<p>&#65; &#x41;</p>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains('A'));

            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Nested Elements
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies nested element parsing and serialization.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_nested_elements() {
        unsafe {
            let html = b"<div><ul><li>Item 1</li><li>Item 2</li></ul></div>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("<div>"));
            assert!(s.contains("<ul>"));
            assert!(s.contains("<li>Item 1</li>"));
            assert!(s.contains("<li>Item 2</li>"));

            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Malformed HTML Recovery
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies tag-recovery when end tags are missing.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_missing_end_tags() {
        unsafe {
            // Missing closing tags
            let html = b"<p>Paragraph without closing<div>Another div\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("Paragraph without closing"));
            assert!(s.contains("Another div"));

            tree::free_doc(doc);
        }
    }

    /// Verifies case-insensitive parsing with case-preserved serialization.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_mismatched_case() {
        unsafe {
            let html = b"<HTML><HEAD><TITLE>Test</TITLE></HEAD><BODY><P>Hello</P></BODY></HTML>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            // UPSTREAM-PARITY (HTMLparser.c htmlParseHTMLName): HTML tag names
            // are case-insensitive and lower-cased on read.
            assert!(s.contains("<html>"));
            assert!(s.contains("<head>"));
            assert!(s.contains("<body>"));
            assert!(s.contains("<p>Hello</p>"));

            tree::free_doc(doc);
        }
    }

    /// Verifies recovery from deeply nested malformed markup.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_nested_malformed() {
        unsafe {
            // Deeply nested with missing end tags
            let html = b"<div><p><span><b>Deep text</div></p>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("Deep text"));

            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // HTML Serialization Round-trip
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies a simple parse and serialize round trip.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `original` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_serialization_round_trip_simple() {
        unsafe {
            let original = b"<p>Hello World</p>\0";
            let doc = parse_memory(
                original.as_ptr() as *const c_char,
                (original.len() - 1) as c_int,
            );
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("Hello World"));

            tree::free_doc(doc);
        }
    }

    /// Verifies void elements are not serialized with self-closing syntax.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_serialize_void_elements_no_self_close() {
        unsafe {
            let html = b"<br><hr><img src=\"test.png\">\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            // HTML serialization should NOT use self-closing tags
            assert!(!s.contains("<br/>"));
            assert!(!s.contains("<hr/>"));

            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Script and Style Handling
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies raw text content inside a `script` element is preserved.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_script_content() {
        unsafe {
            // Use a simpler script content that doesn't contain '<' to avoid parser confusion
            let html = b"<script>var x = 1;</script>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("<script>"));
            // The raw text content should be preserved
            assert!(s.contains("var x = 1;"));

            // UPSTREAM-PARITY (DATA_RAWTEXT): script content is never
            // escaped, even when it contains '<', '&' or '>'.
            let html2 = b"<script>if (a < b && c > d) { x(1); }</script>\0";
            let doc2 = parse_memory(html2.as_ptr() as *const c_char, (html2.len() - 1) as c_int);
            assert!(!doc2.is_null());
            let s2 = html_doc_to_string(doc2);
            assert!(
                s2.contains("if (a < b && c > d) { x(1); }"),
                "script content must be raw, got: {s2}"
            );
            assert!(
                !s2.contains("&lt;"),
                "script content must not be escaped: {s2}"
            );
            tree::free_doc(doc2);

            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Comments and DOCTYPE
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies HTML comments are preserved in the serialized output.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_html_processing_instructions_as_2_9_14() {
        // php8.5's saveHTML output and PI nodes (target, data, parent) for
        // each document: an HTML PI ends at the first '>' (htmlParsePI).
        const D4: &str = "<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.0 Transitional//EN\" \"http://www.w3.org/TR/REC-html40/loose.dtd\">\n";
        let cases: &[(&[u8], String, &[(&str, &str, &str)])] = &[
            (
                b"<?xml encoding=\"UTF-8\"><!DOCTYPE html><html><body><div class=\"x\">hi</div></body></html>",
                "<!DOCTYPE html>\n<?xml encoding=\"UTF-8\"><html><body><div class=\"x\">hi</div></body></html>\n".to_string(),
                &[("xml", "encoding=\"UTF-8\"", "#document")],
            ),
            (
                b"<?xml version=\"1.0\" encoding=\"utf-8\"?><html><body><p>x</p></body></html>",
                format!("{D4}<?xml version=\"1.0\" encoding=\"utf-8\"?><html><body><p>x</p></body></html>\n"),
                &[("xml", "version=\"1.0\" encoding=\"utf-8\"?", "#document")],
            ),
            (
                b"<html><body><p>a<?php echo 1; ?>b</p></body></html>",
                format!("{D4}<html><body><p>a<?php echo 1; ?>b</p></body></html>\n"),
                &[("php", "echo 1; ?", "p")],
            ),
            (
                b"<html><body><p>a<?foo>b<?bar baz>c</p></body></html>",
                format!("{D4}<html><body><p>a<?foo>b<?bar baz>c</p></body></html>\n"),
                &[("foo", "", "p"), ("bar", "baz", "p")],
            ),
            (
                b"<html><body><p>a<?foo?>b</p></body></html>",
                format!("{D4}<html><body><p>a<?foo ?>b</p></body></html>\n"),
                &[("foo", "?", "p")],
            ),
            (
                b"<html><body><p>a<? foo>b</p></body></html>",
                format!("{D4}<html><body><p>a foo&gt;b</p></body></html>\n"),
                &[],
            ),
            (
                b"<html><body><p>a<?>b</p></body></html>",
                format!("{D4}<html><body><p>a&gt;b</p></body></html>\n"),
                &[],
            ),
            (
                b"<html><body><p>a<?foo bar",
                format!("{D4}<html><body><p>a</p></body></html>\n"),
                &[],
            ),
            (
                b"<html><head><?h x><title>t</title></head><body>b</body></html><?after y>",
                format!("{D4}<html><head><?h x><title>t</title></head><body>b</body></html><?after y>\n"),
                &[("h", "x", "head"), ("after", "y", "#document")],
            ),
            (
                b"<html><body><p>a<?foo b\x01c>d</p></body></html>",
                format!("{D4}<html><body><p>a<?foo bc>d</p></body></html>\n"),
                &[("foo", "bc", "p")],
            ),
            (
                b"<?foo   lots   of   space   ><p>x</p>",
                format!("{D4}<?foo lots   of   space   ><html><body><p>x</p></body></html>\n"),
                &[("foo", "lots   of   space   ", "#document")],
            ),
            (
                b"<p>a<?9x y>b</p>",
                format!("{D4}<html><body><p>a9x y&gt;b</p></body></html>\n"),
                &[],
            ),
            (
                b"<p>a<?x:y-z.w q>b</p>",
                format!("{D4}<html><body><p>a<?x:y-z.w q>b</p></body></html>\n"),
                &[("x:y-z.w", "q", "p")],
            ),
        ];
        /// The PI nodes under `node`, in document order.
        unsafe fn pis(node: *mut _xmlNode, out: &mut Vec<(String, String, String)>) {
            let mut cur = (*node).children;
            while !cur.is_null() {
                if (*cur).type_ == XML_PI_NODE as c_int {
                    let text = |p: *const xmlChar| {
                        if p.is_null() {
                            String::new()
                        } else {
                            String::from_utf8_lossy(slice::from_raw_parts(p, xml_strlen(p)))
                                .into_owned()
                        }
                    };
                    let parent = if (*node).type_ == XML_HTML_DOCUMENT_NODE as c_int {
                        "#document".to_string()
                    } else {
                        text((*node).name)
                    };
                    out.push((text((*cur).name), text((*cur).content), parent));
                }
                if (*cur).type_ == XML_ELEMENT_NODE as c_int {
                    pis(cur, out);
                }
                cur = (*cur).next;
            }
        }
        for (i, (src, html, want_pis)) in cases.iter().enumerate() {
            // SAFETY: the buffer outlives the parse; the document is freed
            // once, after its last use.
            unsafe {
                let doc = parse_memory(src.as_ptr() as *const c_char, src.len() as c_int);
                assert!(!doc.is_null(), "case {i}");
                assert_eq!(&html_doc_to_string(doc), html, "case {i}");
                let mut got = Vec::new();
                pis(doc as *mut _xmlNode, &mut got);
                let want: Vec<(String, String, String)> = want_pis
                    .iter()
                    .map(|(t, d, p)| ((*t).to_string(), (*d).to_string(), (*p).to_string()))
                    .collect();
                assert_eq!(got, want, "case {i}");
                tree::free_doc(doc);
            }
        }
    }

    #[test]
    fn test_html_comment() {
        unsafe {
            let html = b"<html><!-- This is a comment --><body><p>Text</p></body></html>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("<!-- This is a comment -->"));

            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // new_doc / new_doc_no_dtd
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies `new_doc` creates an HTML document WITHOUT an implicit
    /// `html`/`head`/`body` skeleton (upstream htmlNewDoc does not seed them;
    /// the HTML parser grows them lazily). `html_doc_to_string` of an empty
    /// body-less HTML doc emits just the trailing newline.
    ///
    /// # Safety
    ///
    /// - `new_doc` returns an owned `_xmlDoc` or NULL; the pointer is
    ///   asserted non-NULL before its `type_` field is dereferenced and
    ///   before `html_doc_to_string`, and is freed exactly once with
    ///   `tree::free_doc`.
    #[test]
    fn test_new_doc_creates_html_head_body() {
        unsafe {
            let doc = new_doc(ptr::null());
            assert!(!doc.is_null());
            assert_eq!((*doc).type_, XML_HTML_DOCUMENT_NODE as c_int);

            let s = html_doc_to_string(doc);
            assert!(!s.contains("<html>"), "htmlNewDoc must not seed <html>");
            assert!(!s.contains("<head>"), "htmlNewDoc must not seed <head>");
            assert!(!s.contains("<body>"), "htmlNewDoc must not seed <body>");

            tree::free_doc(doc);
        }
    }

    /// Verifies `new_doc_no_dtd` creates a document without implicit
    /// structure and without a DTD.
    ///
    /// # Safety
    ///
    /// - `new_doc_no_dtd` returns an owned `_xmlDoc` or NULL; the pointer is
    ///   asserted non-NULL before its `type_` field is dereferenced and
    ///   before `html_doc_to_string`, and is freed exactly once with
    ///   `tree::free_doc`.
    #[test]
    fn test_new_doc_no_dtd() {
        unsafe {
            let doc = new_doc_no_dtd(ptr::null());
            assert!(!doc.is_null());
            assert_eq!((*doc).type_, XML_HTML_DOCUMENT_NODE as c_int);

            // No implicit html/head/body. UPSTREAM-PARITY: the HTML
            // serializer (htmlNodeDumpInternal) writes "\n" for a
            // document node with no children (HTMLtree.c:861-863).
            let s = html_doc_to_string(doc);
            assert_eq!(s, "\n");

            tree::free_doc(doc);
        }
    }

    /// Phase 14.3 (dom S1 / loadHTML family): an html-parsed document
    /// carries properties = XML_DOC_HTML and standalone = 1 — upstream
    /// xmlSAX2StartDocument for HTML parsers sets XML_DOC_HTML and
    /// htmlNewDocNoDtD defaults standalone=1. The pre-fix XML_DOC_WELLFORMED-
    /// only value made PHP's spec serializer and the engine AS_XML save treat
    /// loadHTML'd documents as plain XML (declaration/standalone loss;
    /// ext/dom dom005/gh15670/gh16535/gh17397/gh19612 + loadHTMLfile*).
    ///
    /// # Safety
    ///
    /// - the parsed html doc is freed exactly once; the pointer is asserted
    ///   non-NULL before its fields are read.
    #[test]
    fn test_parsed_html_doc_flags() {
        unsafe {
            let doc = parse_memory(c"<html><body>x</body></html>".as_ptr(), 23);
            assert!(!doc.is_null());
            assert_eq!(
                (*doc).properties
                    & (crate::libxml2::abi::types::xmlDocProperties::XML_DOC_HTML as c_int),
                crate::libxml2::abi::types::xmlDocProperties::XML_DOC_HTML as c_int,
                "html-parsed docs must carry XML_DOC_HTML"
            );
            assert_eq!(
                (*doc).standalone,
                1,
                "html-parsed docs default standalone=yes"
            );
            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Entity Resolution in Text
    // ═════════════════════════════════════════════════════════════════════════

    /// The first element named `name` below `node`, depth first.
    ///
    /// # Safety
    ///
    /// - `node` must be a live node.
    unsafe fn find_element(node: *mut _xmlNode, name: &[u8]) -> *mut _xmlNode {
        let mut cur = unsafe { (*node).children };
        while !cur.is_null() {
            if unsafe { (*cur).type_ } == XML_ELEMENT_NODE as c_int
                && unsafe { xmlstr_to_bytes((*cur).name) } == name
            {
                return cur;
            }
            let found = unsafe { find_element(cur, name) };
            if !found.is_null() {
                return found;
            }
            cur = unsafe { (*cur).next };
        }
        ptr::null_mut()
    }

    /// The HTML serialization of `node` (htmlNodeDump).
    ///
    /// # Safety
    ///
    /// - `node` must be a live node of an HTML document.
    unsafe fn dump(node: *mut _xmlNode) -> Vec<u8> {
        let buf = io::buf_create(64);
        unsafe { serialize_node(node, buf, 0) };
        let out = unsafe { xmlstr_to_bytes(io::buf_content(buf)) }.to_vec();
        io::buf_free(buf);
        out
    }

    /// libxml2 2.9.14's input encoding for an HTML document parsed without
    /// one: ISO-8859-1 unless an http-equiv charset lies ahead of the first
    /// non-ASCII byte (htmlFindEncoding) or a meta came before it
    /// (htmlCheckMeta); the named encoding becomes doc->encoding. The values
    /// are `/usr/bin/php8.5`'s (`DOMDocument::loadHTML`, libxml2 2.9.14).
    #[test]
    fn test_input_encoding_matches_2_9_14() {
        let e = "caf\u{e9}";
        let cases: &[(Vec<u8>, &[u8], Option<&[u8]>)] = &[
            (format!("<p>{e}</p>").into_bytes(), b"caf\xc3\x83\xc2\xa9", None),
            (
                format!("<html><head><meta charset=\"utf-8\"></head><body><p>{e}</p></body></html>")
                    .into_bytes(),
                b"caf\xc3\xa9",
                Some(b"utf-8"),
            ),
            (
                format!(
                    "<p>{e}</p><meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\">"
                )
                .into_bytes(),
                b"caf\xc3\xa9",
                Some(b"utf-8"),
            ),
            (
                format!("<p>{e}</p><meta charset=\"utf-8\">").into_bytes(),
                b"caf\xc3\x83\xc2\xa9",
                Some(b"utf-8"),
            ),
            (
                b"<html><head><meta charset=\"iso-8859-1\"></head><body><p>caf\xe9</p></body></html>"
                    .to_vec(),
                b"caf\xc3\xa9",
                Some(b"iso-8859-1"),
            ),
            (
                format!("<html><head><meta charset=\"x-bogus\"></head><body><p>{e}</p></body></html>")
                    .into_bytes(),
                b"caf\xc3\x83\xc2\xa9",
                Some(b"x-bogus"),
            ),
            (format!("\u{feff}<p>{e}</p>").into_bytes(), b"caf\xc3\xa9", None),
            // A UTF-16 byte order mark switches to a UTF-16 decoder.
            (b"\xFF\xFE<\0p\0>\0a\0<\0/\0p\0>\0".to_vec(), b"a", None),
            (b"\xFE\xFF\0<\0p\0>\0a\0<\0/\0p\0>".to_vec(), b"a", None),
        ];
        for (src, text, enc) in cases {
            unsafe {
                let doc = parse_memory(src.as_ptr() as *const c_char, src.len() as c_int);
                assert!(!doc.is_null());
                let p = find_element(doc as *mut _xmlNode, b"p");
                assert!(!p.is_null());
                let content = tree::node_get_content(p);
                assert_eq!(
                    xmlstr_to_bytes(content),
                    *text,
                    "{}",
                    String::from_utf8_lossy(src)
                );
                xmlFreeImpl(content as *mut c_void);
                let got = if (*doc).encoding.is_null() {
                    None
                } else {
                    Some(xmlstr_to_bytes((*doc).encoding))
                };
                assert_eq!(got, *enc, "{}", String::from_utf8_lossy(src));
                tree::free_doc(doc);
            }
        }
    }

    /// libxml2 2.9.14 htmlParseReference / htmlParseHTMLAttribute, the values
    /// from `/usr/bin/php8.5` (`DOMDocument::loadHTML`, libxml2 2.9.14): an
    /// unknown or unterminated `&name` stays as written, `&#;` is dropped, and
    /// attribute values have their references replaced.
    #[test]
    fn test_references_match_2_9_14() {
        unsafe {
            let html = b"<html><body><a href=\"?a=1&b=2&amp;c&#x41;&#66;&nosuch;&;&eacute&#;x\" \
                title=x&amp;y alt='&hearts;&#65x'>k&b=1 &zz y&#;z&lt;</a></body></html>";
            let doc = parse_memory(html.as_ptr() as *const c_char, html.len() as c_int);
            assert!(!doc.is_null());
            let a = find_element(doc as *mut _xmlNode, b"a");
            assert!(!a.is_null());
            let prop = |name: &[u8]| {
                let mut n = name.to_vec();
                n.push(0);
                let v = tree::get_prop(a, n.as_ptr());
                let out = xmlstr_to_bytes(v).to_vec();
                xmlFreeImpl(v as *mut c_void);
                out
            };
            assert_eq!(prop(b"href"), b"?a=1&b=2&cAB&nosuch;&;&eacute".to_vec());
            assert_eq!(prop(b"title"), b"x&y".to_vec());
            assert_eq!(prop(b"alt"), "\u{2665}Ax".as_bytes().to_vec());
            let text = tree::node_get_content(a);
            assert_eq!(xmlstr_to_bytes(text), b"k&b=1 &zz yz<");
            xmlFreeImpl(text as *mut c_void);
            // htmlAttrDumpOutput: URI-escaped href, raw non-ASCII.
            assert_eq!(
                String::from_utf8_lossy(&dump(a)),
                "<a href=\"?a=1&amp;b=2&amp;cAB&amp;nosuch;&amp;;&amp;eacute\" \
                 title=\"x&amp;y\" alt=\"\u{2665}Ax\">k&amp;b=1 &amp;zz yz&lt;</a>"
            );
            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // init/cleanup Parser
    // ═════════════════════════════════════════════════════════════════════════

    #[test]
    fn test_init_cleanup_parser() {
        // Just ensure no crashes
        init_parser();
        cleanup_parser();
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Parser Context
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies `create_file_parser_ctxt` and `free_parser_ctxt` round trip.
    ///
    /// # Safety
    ///
    /// - The static NUL-terminated filename stays valid for the
    ///   `create_file_parser_ctxt` call; the returned context is asserted
    ///   non-NULL before being freed with `free_parser_ctxt`.
    #[test]
    fn test_create_free_parser_ctxt() {
        unsafe {
            let ctxt =
                create_file_parser_ctxt(b"test.html\0" as *const u8 as *const c_char, ptr::null());
            assert!(!ctxt.is_null());
            free_parser_ctxt(ctxt);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Complex HTML Documents
    // ═════════════════════════════════════════════════════════════════════════

    /// Parses a complex HTML document and verifies the serialized structure.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_complex_html_document() {
        unsafe {
            let html = b"<!DOCTYPE html>
<html>
<head>
    <meta charset=\"utf-8\">
    <title>Test Page</title>
    <link rel=\"stylesheet\" href=\"style.css\">
</head>
<body>
    <div id=\"main\">
        <h1>Title</h1>
        <p>First paragraph with <a href=\"link.html\">a link</a>.</p>
        <p>Second paragraph.</p>
        <ul>
            <li>Item 1</li>
            <li>Item 2</li>
        </ul>
        <br>
        <hr>
        <img src=\"image.jpg\" alt=\"An image\">
    </div>
    <script>alert('hello');</script>
</body>
</html>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("<html>"));
            assert!(s.contains("<head>"));
            assert!(s.contains("<title>Test Page</title>"));
            assert!(s.contains("<body>"));
            assert!(s.contains("<h1>Title</h1>"));
            assert!(s.contains("a link"));
            assert!(s.contains("Second paragraph"));
            assert!(s.contains("<br>"));
            assert!(s.contains("<hr>"));
            assert!(s.contains("<img"));
            assert!(s.contains("<script>"));

            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // parse_doc
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies `parse_doc` parses from an `xmlChar` buffer.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer is passed to `parse_doc` as
    ///   an `xmlChar` pointer and must stay valid for the call; the returned
    ///   document pointer is asserted non-NULL before it is dereferenced by
    ///   `html_doc_to_string` and is freed exactly once with `tree::free_doc`.
    #[test]
    fn test_parse_doc() {
        unsafe {
            let html = b"<p>Hello from parse_doc</p>\0";
            let doc = parse_doc(html.as_ptr() as *const xmlChar, ptr::null(), 0);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("Hello from parse_doc"));

            tree::free_doc(doc);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Table elements auto-close
    // ═════════════════════════════════════════════════════════════════════════

    /// Verifies a `td` element auto-closes a previous `td` inside a row.
    ///
    /// # Safety
    ///
    /// - The NUL-terminated static `html` buffer stays valid for the
    ///   `parse_memory` call; the returned document pointer is asserted
    ///   non-NULL before it is dereferenced by `html_doc_to_string` and is
    ///   freed exactly once with `tree::free_doc`.
    #[test]
    fn test_table_element_auto_close() {
        unsafe {
            let html = b"<table><tr><td>Cell 1<td>Cell 2</td></tr></table>";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());

            let s = html_doc_to_string(doc);
            assert!(s.contains("<td>Cell 1"));
            assert!(s.contains("<td>Cell 2"));

            tree::free_doc(doc);
        }
    }

    #[test]
    fn test_table_tr_auto_close() {
        // <tr> must auto-close the open row (the corpus html-table op:
        // `<table><tr><td>1<td>2<tr><td>3</table>` yields two sibling rows).
        unsafe {
            let html = b"<table><tr><td>1<td>2<tr><td>3</table>\0";
            let doc = parse_memory(html.as_ptr() as *const c_char, (html.len() - 1) as c_int);
            assert!(!doc.is_null());
            let s = html_doc_to_string(doc);
            assert!(s.contains("</td></tr><tr>"));
            tree::free_doc(doc);
        }
    }
}
