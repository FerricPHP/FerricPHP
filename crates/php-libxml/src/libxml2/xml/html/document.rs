// Derived from libxml2 2.9.14 HTMLparser.c, SAX2.c and parser.c. Similarity metric to original: 24%
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Author: Daniel Veillard
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! The HTML tree builder of libxml2 2.9.14, the version PHP's C build runs
//! on: `htmlParseDocument` and what it calls (`htmlParseContentInternal`,
//! `htmlParseElementInternal`, the start and end tags, character data,
//! references, comments, the DOCTYPE, script and style content), the
//! element-name stack with its implied and auto-closed elements
//! (`htmlCheckImplied`, `htmlCheckParagraph`, `htmlAutoClose*`), and the
//! tree side of the default SAX handler (`xmlSAX2StartElement`,
//! `xmlSAX2Text`, `xmlSAX2Comment`, `xmlSAX2InternalSubset`, ...).
//!
//! The grammar works on the open-element names (`name_tab`), as C's does
//! on `ctxt->nameTab`; the tree is built through the SAX layer below,
//! whose insertion point is `current` (`ctxt->node`).

use super::*;

/// `HTML_PARSER_BUFFER_SIZE`: the longest HTML name.
const HTML_PARSER_BUFFER_SIZE: usize = 100;
/// `HTML_PARSER_BIG_BUFFER_SIZE`: character data is handed on in runs of
/// at most this many bytes.
const HTML_PARSER_BIG_BUFFER_SIZE: usize = 1000;
/// `XML_HTML_STRUCURE_ERROR`.
const XML_HTML_STRUCURE_ERROR: c_int = 800;
/// `XML_NS_ERR_QNAME`.
const XML_NS_ERR_QNAME: c_int = 201;
/// `HTML_PARSE_RECOVER`.
const HTML_PARSE_RECOVER: c_int = 1;

const XML_PARSER_EOF: c_int =
    crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_EOF as c_int;

// ─── cursor ────────────────────────────────────────────────────────────────

/// `CUR`: the byte at the cursor, 0 at the end of the input.
fn cur(ctxt: &HtmlParserCtxt) -> u8 {
    ctxt.byte_at(ctxt.input_pos)
}

/// `NXT(n)`.
fn nxt(ctxt: &HtmlParserCtxt, n: usize) -> u8 {
    ctxt.byte_at(ctxt.input_pos + n)
}

/// `UPP(n)`.
fn upp(ctxt: &HtmlParserCtxt, n: usize) -> u8 {
    nxt(ctxt, n).to_ascii_uppercase()
}

/// Whether `<!DOCTYPE` (any case) is at the cursor.
fn at_doctype(ctxt: &HtmlParserCtxt) -> bool {
    cur(ctxt) == b'<' && nxt(ctxt, 1) == b'!' && (2..9).all(|i| upp(ctxt, i) == b"..DOCTYPE"[i])
}

/// Whether `<!--` is at the cursor.
fn at_comment(ctxt: &HtmlParserCtxt) -> bool {
    cur(ctxt) == b'<' && nxt(ctxt, 1) == b'!' && nxt(ctxt, 2) == b'-' && nxt(ctxt, 3) == b'-'
}

/// `SKIP(n)`: `n` known bytes, none a newline.
fn skip(ctxt: &mut HtmlParserCtxt, n: usize) {
    ctxt.input_pos = (ctxt.input_pos + n).min(ctxt.input_len.max(ctxt.input_pos));
}

/// `IS_BLANK_CH`.
const fn is_blank(c: u8) -> bool {
    matches!(c, 0x20 | 0x09 | 0x0A | 0x0D)
}

/// `htmlSkipBlankChars`.
fn skip_blanks(ctxt: &mut HtmlParserCtxt) {
    while ctxt.input_pos < ctxt.input_len && is_blank(cur(ctxt)) {
        if cur(ctxt) == b'\n' {
            ctxt.line += 1;
        }
        ctxt.input_pos += 1;
    }
}

/// `NEXTL(l)`: past the character of `l` bytes at the cursor.
fn next_l(ctxt: &mut HtmlParserCtxt, l: usize) {
    if cur(ctxt) == b'\n' {
        ctxt.line += 1;
    }
    ctxt.input_pos = (ctxt.input_pos + l).min(ctxt.input_len.max(ctxt.input_pos));
}

/// Raise a fatal parser error (`__xmlErrEncoding`, `xmlFatalErrMsgStr`):
/// the context is no longer well-formed and, outside recovery mode, SAX is
/// disabled.
fn fatal_err(ctxt: &mut HtmlParserCtxt, code: c_int, msg: &[u8]) {
    // SAFETY: `ctxt.host` is NULL or the live host context.
    unsafe {
        raise_parser_error(
            ctxt,
            crate::libxml2::abi::types::XML_FROM_PARSER,
            code,
            crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_FATAL as c_int,
            msg,
        );
    }
    if ctxt.options & HTML_PARSE_RECOVER == 0 {
        set_disable_sax(ctxt);
    }
}

/// `ctxt->disableSAX = 1`.
fn set_disable_sax(ctxt: &mut HtmlParserCtxt) {
    ctxt.disable_sax = true;
    if !ctxt.host.is_null() {
        // SAFETY: `host` is the live host context.
        unsafe { (*ctxt.host).disableSAX = 1 };
    }
}

/// The "Bytes: 0x.." text of an encoding error, 4 bytes when there are.
fn bytes_text(ctxt: &HtmlParserCtxt) -> String {
    if ctxt.input_len - ctxt.input_pos.min(ctxt.input_len) >= 4 {
        format!(
            "Bytes: 0x{:02X} 0x{:02X} 0x{:02X} 0x{:02X}\n",
            cur(ctxt),
            nxt(ctxt, 1),
            nxt(ctxt, 2),
            nxt(ctxt, 3)
        )
    } else {
        format!("Bytes: 0x{:02X}\n", cur(ctxt))
    }
}

/// libxml2 2.9.14 `xmlNextChar` on an HTML input: past one character. A
/// NUL byte is never passed (a memory input does not grow). Before the
/// encoding is settled the input is read a byte at a time; in UTF-8 an
/// ill-formed sequence is an encoding error, and the input is then read as
/// ISO-8859-1 a byte at a time.
pub(super) fn next_char(ctxt: &mut HtmlParserCtxt) {
    if ctxt.instate == XML_PARSER_EOF {
        return;
    }
    let c = cur(ctxt);
    if c == 0 {
        return;
    }
    if c == b'\n' {
        ctxt.line += 1;
    }
    if ctxt.charset_pending || ctxt.charset_latin1 {
        ctxt.input_pos += 1;
        return;
    }
    if c & 0x80 == 0 {
        ctxt.input_pos += 1;
        return;
    }
    let b1 = nxt(ctxt, 1);
    if c == 0xC0 || b1 & 0xC0 != 0x80 {
        return next_char_encoding_error(ctxt);
    }
    if c & 0xE0 != 0xE0 {
        ctxt.input_pos += 2;
        return;
    }
    let b2 = nxt(ctxt, 2);
    if b2 & 0xC0 != 0x80 {
        return next_char_encoding_error(ctxt);
    }
    let val = if c & 0xF0 == 0xF0 {
        let b3 = nxt(ctxt, 3);
        if c & 0xF8 != 0xF0 || b3 & 0xC0 != 0x80 {
            return next_char_encoding_error(ctxt);
        }
        ctxt.input_pos += 4;
        (u32::from(c) & 0x7) << 18
            | (u32::from(b1) & 0x3F) << 12
            | (u32::from(b2) & 0x3F) << 6
            | (u32::from(b3) & 0x3F)
    } else {
        ctxt.input_pos += 3;
        (u32::from(c) & 0xF) << 12 | (u32::from(b1) & 0x3F) << 6 | (u32::from(b2) & 0x3F)
    };
    if (0xD800..0xE000).contains(&val) || (0xFFFE..0x10000).contains(&val) || val >= 0x11_0000 {
        let msg = format!("Char 0x{val:X} out of allowed range\n");
        fatal_err(ctxt, XML_ERR_INVALID_CHAR, msg.as_bytes());
    }
}

/// `xmlNextChar`'s `encoding_error`.
fn next_char_encoding_error(ctxt: &mut HtmlParserCtxt) {
    let mut msg = b"Input is not proper UTF-8, indicate encoding !\n".to_vec();
    if ctxt.input_len - ctxt.input_pos.min(ctxt.input_len) >= 4 {
        msg.extend_from_slice(bytes_text(ctxt).as_bytes());
    }
    fatal_err(ctxt, XML_ERR_INVALID_CHAR, &msg);
    ctxt.charset_latin1 = true;
    ctxt.input_pos += 1;
}

/// libxml2 2.9.14 `htmlCurrentChar`: the character at the cursor and its
/// length in bytes (0 at the end of the input). A NUL byte inside the input
/// reads as a space, after an error. Before the encoding is known, the
/// first non-ASCII byte settles it (an http-equiv meta ahead, ISO-8859-1
/// otherwise); an ill-formed UTF-8 sequence later switches the rest of an
/// input without a decoder to ISO-8859-1.
pub(super) fn cur_char(ctxt: &mut HtmlParserCtxt) -> (u32, usize) {
    if ctxt.instate == XML_PARSER_EOF {
        return (0, 0);
    }
    if ctxt.charset_pending || ctxt.charset_latin1 {
        let c = cur(ctxt);
        if c < 0x80 {
            if c == 0 && ctxt.input_pos < ctxt.input_len {
                html_err(
                    ctxt,
                    XML_ERR_INVALID_CHAR,
                    b"Char 0x0 out of allowed range\n",
                );
                return (u32::from(b' '), 1);
            }
            return (u32::from(c), 1);
        }
        ctxt.charset_latin1 = false;
        html_guess_encoding(ctxt);
    }
    let c = cur(ctxt);
    if c & 0x80 == 0 {
        if c == 0 && ctxt.input_pos < ctxt.input_len {
            html_err(
                ctxt,
                XML_ERR_INVALID_CHAR,
                b"Char 0x0 out of allowed range\n",
            );
            return (u32::from(b' '), 1);
        }
        return (u32::from(c), 1);
    }
    let decoded = (|| {
        if c & 0x40 == 0 {
            return None;
        }
        let b1 = nxt(ctxt, 1);
        if b1 & 0xC0 != 0x80 {
            return None;
        }
        if c & 0xE0 != 0xE0 {
            let val = (u32::from(c) & 0x1F) << 6 | (u32::from(b1) & 0x3F);
            return (val >= 0x80).then_some((val, 2));
        }
        let b2 = nxt(ctxt, 2);
        if b2 & 0xC0 != 0x80 {
            return None;
        }
        if c & 0xF0 != 0xF0 {
            let val =
                (u32::from(c) & 0xF) << 12 | (u32::from(b1) & 0x3F) << 6 | (u32::from(b2) & 0x3F);
            return (val >= 0x800).then_some((val, 3));
        }
        let b3 = nxt(ctxt, 3);
        if c & 0xF8 != 0xF0 || b3 & 0xC0 != 0x80 {
            return None;
        }
        let val = (u32::from(c) & 0x7) << 18
            | (u32::from(b1) & 0x3F) << 12
            | (u32::from(b2) & 0x3F) << 6
            | (u32::from(b3) & 0x3F);
        (val >= 0x10000).then_some((val, 4))
    })();
    if let Some((val, len)) = decoded {
        if !html_is_char(val) {
            let msg = format!("Char 0x{val:X} out of allowed range\n");
            html_err(ctxt, XML_ERR_INVALID_CHAR, msg.as_bytes());
        }
        return (val, len);
    }
    // encoding_error: the "Bytes:" text is an unused argument in C.
    html_err(
        ctxt,
        XML_ERR_INVALID_ENCODING,
        b"Input is not proper UTF-8, indicate encoding !\n",
    );
    if !ctxt.decoder_installed {
        html_switch_rest(ctxt, b"ISO-8859-1");
    }
    (u32::from(cur(ctxt)), 1)
}

/// `COPY_BUF`: a one-byte character is stored as its low byte, a longer one
/// as UTF-8.
fn copy_buf(buf: &mut Vec<u8>, l: usize, c: u32) {
    if l == 1 {
        buf.push(c as u8);
    } else {
        push_c_utf8(buf, c);
    }
}

/// HTMLparser.c's inline UTF-8 encoder, which encodes any value.
pub(super) fn push_c_utf8(out: &mut Vec<u8>, c: u32) {
    let bits: i32 = if c < 0x80 {
        out.push(c as u8);
        -6
    } else if c < 0x800 {
        out.push((((c >> 6) & 0x1F) | 0xC0) as u8);
        0
    } else if c < 0x10000 {
        out.push((((c >> 12) & 0x0F) | 0xE0) as u8);
        6
    } else {
        out.push((((c >> 18) & 0x07) | 0xF0) as u8);
        12
    };
    let mut b = bits;
    while b >= 0 {
        out.push((((c >> b) & 0x3F) | 0x80) as u8);
        b -= 6;
    }
}

// ─── the element-name stack ────────────────────────────────────────────────

/// `ctxt->name`: the innermost open element.
fn cur_name(ctxt: &HtmlParserCtxt) -> Option<Vec<u8>> {
    ctxt.name_tab.last().cloned()
}

/// Whether the innermost open element is `name`.
fn cur_name_is(ctxt: &HtmlParserCtxt, name: &[u8]) -> bool {
    ctxt.name_tab.last().is_some_and(|n| n == name)
}

/// `htmlnamePush`.
fn name_push(ctxt: &mut HtmlParserCtxt, value: &[u8]) {
    if ctxt.html_level < 3 && value == b"head" {
        ctxt.html_level = 3;
    }
    if ctxt.html_level < 10 && value == b"body" {
        ctxt.html_level = 10;
    }
    ctxt.name_tab.push(value.to_vec());
}

/// `htmlnamePop`.
fn name_pop(ctxt: &mut HtmlParserCtxt) {
    ctxt.name_tab.pop();
}

/// `htmlGetEndPriority`.
fn end_priority(name: &[u8]) -> c_int {
    match name {
        b"div" => 150,
        b"td" | b"th" => 160,
        b"tr" => 170,
        b"thead" | b"tbody" | b"tfoot" => 180,
        b"table" => 190,
        b"head" | b"body" => 200,
        b"html" => 220,
        _ => 100,
    }
}

/// `htmlTagLookup`.
fn tag_desc(name: &[u8]) -> Option<&'static crate::libxml2::abi::exports_html::_htmlElemDesc> {
    crate::libxml2::abi::exports_html::html_tag_desc(name)
}

/// `htmlAutoCloseOnClose`: an end tag closes the elements opened inside the
/// element it names, unless one of them has a higher end priority.
unsafe fn auto_close_on_close(ctxt: &mut HtmlParserCtxt, newtag: &[u8]) {
    let priority = end_priority(newtag);
    let mut found = false;
    for n in ctxt.name_tab.iter().rev() {
        if n == newtag {
            found = true;
            break;
        }
        if end_priority(n) > priority {
            return;
        }
    }
    if !found {
        return;
    }
    while let Some(name) = cur_name(ctxt) {
        if name == newtag {
            break;
        }
        if tag_desc(&name).is_some_and(|i| i.endTag == 3) {
            let msg = mismatch_msg(newtag, &name);
            html_err(ctxt, XML_ERR_TAG_NAME_MISMATCH, &msg);
        }
        unsafe { sax_end_element(ctxt, &name) };
        name_pop(ctxt);
    }
}

/// "Opening and ending tag mismatch: %s and %s\n".
fn mismatch_msg(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut msg = b"Opening and ending tag mismatch: ".to_vec();
    msg.extend_from_slice(a);
    msg.extend_from_slice(b" and ");
    msg.extend_from_slice(b);
    msg.push(b'\n');
    msg
}

/// `htmlAutoCloseOnEnd`: close every open element.
pub(super) unsafe fn auto_close_on_end(ctxt: &mut HtmlParserCtxt) {
    while let Some(name) = cur_name(ctxt) {
        unsafe { sax_end_element(ctxt, &name) };
        name_pop(ctxt);
    }
}

/// `htmlAutoClose`: a start tag closes the open elements `htmlStartClose`
/// says it ends.
unsafe fn auto_close(ctxt: &mut HtmlParserCtxt, newtag: &[u8]) {
    while let Some(name) = cur_name(ctxt) {
        if !crate::libxml2::abi::exports_html::html_start_closes(&name, newtag) {
            break;
        }
        unsafe { sax_end_element(ctxt, &name) };
        name_pop(ctxt);
    }
}

/// `htmlCheckImplied`: open the html, head or body element a new tag
/// implies.
unsafe fn check_implied(ctxt: &mut HtmlParserCtxt, newtag: &[u8]) {
    if ctxt.options & HTML_PARSE_NOIMPLIED != 0 || newtag == b"html" {
        return;
    }
    if ctxt.name_tab.is_empty() {
        name_push(ctxt, b"html");
        unsafe { sax_start_element(ctxt, b"html", &[]) };
    }
    if newtag == b"body" || newtag == b"head" {
        return;
    }
    if ctxt.name_tab.len() <= 1
        && matches!(
            newtag,
            b"script" | b"style" | b"meta" | b"link" | b"title" | b"base"
        )
    {
        // We already saw or generated a head before.
        if ctxt.html_level >= 3 {
            return;
        }
        name_push(ctxt, b"head");
        unsafe { sax_start_element(ctxt, b"head", &[]) };
    } else if !matches!(newtag, b"noframes" | b"frame" | b"frameset") {
        // We already saw or generated a body before.
        if ctxt.html_level >= 10 {
            return;
        }
        if ctxt.name_tab.iter().any(|n| n == b"body" || n == b"head") {
            return;
        }
        name_push(ctxt, b"body");
        unsafe { sax_start_element(ctxt, b"body", &[]) };
    }
}

/// `htmlCheckParagraph`: character data outside any element, or directly
/// in html or head, gets an implied p.
unsafe fn check_paragraph(ctxt: &mut HtmlParserCtxt) {
    let implied = match ctxt.name_tab.last() {
        None => true,
        Some(tag) => tag == b"html" || tag == b"head",
    };
    if implied {
        unsafe {
            auto_close(ctxt, b"p");
            check_implied(ctxt, b"p");
        }
        name_push(ctxt, b"p");
        unsafe { sax_start_element(ctxt, b"p", &[]) };
    }
}

/// `allowPCData`: the elements whose blank content is kept.
const ALLOW_PCDATA: &[&[u8]] = &[
    b"a",
    b"abbr",
    b"acronym",
    b"address",
    b"applet",
    b"b",
    b"bdo",
    b"big",
    b"blockquote",
    b"body",
    b"button",
    b"caption",
    b"center",
    b"cite",
    b"code",
    b"dd",
    b"del",
    b"dfn",
    b"div",
    b"dt",
    b"em",
    b"font",
    b"form",
    b"h1",
    b"h2",
    b"h3",
    b"h4",
    b"h5",
    b"h6",
    b"i",
    b"iframe",
    b"ins",
    b"kbd",
    b"label",
    b"legend",
    b"li",
    b"noframes",
    b"noscript",
    b"object",
    b"p",
    b"pre",
    b"q",
    b"s",
    b"samp",
    b"small",
    b"span",
    b"strike",
    b"strong",
    b"td",
    b"th",
    b"tt",
    b"u",
    b"var",
];

/// `areBlanks`: whether blank character data can be ignored.
unsafe fn are_blanks(ctxt: &HtmlParserCtxt, s: &[u8]) -> bool {
    if !s.iter().all(|&c| is_blank(c)) {
        return false;
    }
    match cur(ctxt) {
        0 => return true,
        b'<' => {}
        _ => return false,
    }
    let Some(name) = ctxt.name_tab.last() else {
        return true;
    };
    if name == b"html" || name == b"head" {
        return true;
    }
    // Only strip CDATA children of the body tag for strict HTML DTDs.
    if name == b"body" && !ctxt.doc.is_null() {
        let dtd = crate::libxml2::xml::dtd::get_int_subset(ctxt.doc);
        if !dtd.is_null() && !unsafe { (*dtd).ExternalID }.is_null() {
            let ext = unsafe { xmlstr_to_bytes((*dtd).ExternalID) };
            if ext.eq_ignore_ascii_case(b"-//W3C//DTD HTML 4.01//EN")
                || ext.eq_ignore_ascii_case(b"-//W3C//DTD HTML 4//EN")
            {
                return true;
            }
        }
    }
    let node = ctxt.current;
    if node.is_null() {
        return false;
    }
    let mut last = unsafe { (*node).last };
    while !last.is_null() && unsafe { (*last).type_ } == XML_COMMENT_NODE as c_int {
        last = unsafe { (*last).prev };
    }
    let allows = |n: *const xmlChar| {
        !n.is_null() && {
            let n = unsafe { xmlstr_to_bytes(n) };
            ALLOW_PCDATA.iter().any(|a| *a == n)
        }
    };
    if last.is_null() {
        if unsafe { (*node).type_ } != XML_ELEMENT_NODE as c_int
            && !unsafe { (*node).content }.is_null()
        {
            return false;
        }
        // Keep the blanks in constructs like `<b> </b>`.
        if ALLOW_PCDATA.iter().any(|a| *a == name.as_slice()) {
            return false;
        }
    } else if unsafe { (*last).type_ } == XML_TEXT_NODE as c_int {
        return false;
    } else if allows(unsafe { (*last).name }) {
        // Keep the blanks in constructs like `<p><b>xy</b> <i>z</i></p>`.
        return false;
    }
    true
}

// ─── the SAX layer ─────────────────────────────────────────────────────────

/// The host context's SAX handler, when callbacks are dispatched.
unsafe fn dispatch_sax(ctxt: &HtmlParserCtxt) -> *mut _xmlSAXHandler {
    if !ctxt.dispatch_sax || ctxt.host.is_null() {
        return ptr::null_mut();
    }
    unsafe { (*ctxt.host).sax }
}

/// `name` in the host context's dictionary, as C passes names; a copy the
/// caller frees when there is none.
unsafe fn sax_name(ctxt: &HtmlParserCtxt, name: &[u8]) -> (*const xmlChar, bool) {
    let dict = unsafe { (*ctxt.host).dict };
    if !dict.is_null() {
        let len = c_int::try_from(name.len()).unwrap_or(c_int::MAX);
        let p =
            unsafe { crate::libxml2::abi::exports_xml2::xmlDictLookup(dict, name.as_ptr(), len) };
        if !p.is_null() {
            return (p, false);
        }
    }
    (unsafe { bytes_to_xmlstr(name) }, true)
}

/// `sax->startElement(ctxt->userData, name, atts)`.
pub(super) unsafe fn sax_start_element(ctxt: &mut HtmlParserCtxt, name: &[u8], attrs: &[HtmlAttr]) {
    let sax = unsafe { dispatch_sax(ctxt) };
    if !ctxt.dispatch_sax {
        unsafe { sax2_start_element(ctxt, name, attrs) };
        return;
    }
    let Some(cb) = (if sax.is_null() {
        None
    } else {
        unsafe { (*sax).startElement }
    }) else {
        return;
    };
    let (name_c, owned) = unsafe { sax_name(ctxt, name) };
    if name_c.is_null() {
        return;
    }
    let mut holder = unsafe { Sax1Attrs::build(attrs) };
    let atts = holder.ptr();
    unsafe {
        cb((*ctxt.host).userData, name_c, atts);
        holder.free();
        if owned {
            xmlFreeImpl(name_c as *mut c_void);
        }
    }
}

/// `sax->endElement(ctxt->userData, name)`.
pub(super) unsafe fn sax_end_element(ctxt: &mut HtmlParserCtxt, name: &[u8]) {
    if !ctxt.dispatch_sax {
        unsafe { sax2_end_element(ctxt) };
        return;
    }
    let sax = unsafe { dispatch_sax(ctxt) };
    let Some(cb) = (if sax.is_null() {
        None
    } else {
        unsafe { (*sax).endElement }
    }) else {
        return;
    };
    let (name_c, owned) = unsafe { sax_name(ctxt, name) };
    if name_c.is_null() {
        return;
    }
    unsafe {
        cb((*ctxt.host).userData, name_c);
        if owned {
            xmlFreeImpl(name_c as *mut c_void);
        }
    }
}

/// Hand `s` to a SAX character callback of the host's handler.
unsafe fn dispatch_chars(
    ctxt: &HtmlParserCtxt,
    pick: impl Fn(&_xmlSAXHandler) -> Option<unsafe extern "C" fn(*mut c_void, *const xmlChar, c_int)>,
    s: &[u8],
) -> bool {
    let sax = unsafe { dispatch_sax(ctxt) };
    if sax.is_null() {
        return false;
    }
    let Some(cb) = pick(unsafe { &*sax }) else {
        return false;
    };
    let s_c = unsafe { bytes_to_xmlstr(s) };
    if s_c.is_null() {
        return true;
    }
    let len = c_int::try_from(s.len()).unwrap_or(c_int::MAX);
    unsafe {
        cb((*ctxt.host).userData, s_c, len);
        xmlFreeImpl(s_c as *mut c_void);
    }
    true
}

/// `sax->characters(ctxt->userData, s, len)`.
pub(super) unsafe fn sax_characters(ctxt: &mut HtmlParserCtxt, s: &[u8]) {
    if !ctxt.dispatch_sax {
        unsafe { sax2_text(ctxt, s, XML_TEXT_NODE as c_int) };
        return;
    }
    unsafe { dispatch_chars(ctxt, |h| h.characters, s) };
}

/// `sax->ignorableWhitespace`: the default handler drops it.
unsafe fn sax_ignorable(ctxt: &mut HtmlParserCtxt, s: &[u8]) {
    if ctxt.dispatch_sax {
        unsafe { dispatch_chars(ctxt, |h| h.ignorableWhitespace, s) };
    }
}

/// `sax->cdataBlock`, or `sax->characters` without one: script and style
/// content.
pub(super) unsafe fn sax_cdata(ctxt: &mut HtmlParserCtxt, s: &[u8]) {
    if !ctxt.dispatch_sax {
        unsafe { sax2_text(ctxt, s, XML_CDATA_SECTION_NODE as c_int) };
        return;
    }
    if !unsafe { dispatch_chars(ctxt, |h| h.cdataBlock, s) } {
        unsafe { dispatch_chars(ctxt, |h| h.characters, s) };
    }
}

/// `ctxt->input->line` as a node stores it.
fn node_line(ctxt: &HtmlParserCtxt) -> u16 {
    u16::try_from(ctxt.line).unwrap_or(u16::MAX)
}

/// `nodePush`.
unsafe fn node_push(ctxt: &mut HtmlParserCtxt, node: *mut _xmlNode) {
    if ctxt.dispatch_sax {
        unsafe { html_node_push(ctxt.host, node) };
    } else {
        ctxt.node_tab.push(node);
    }
    ctxt.current = node;
}

/// `nodePop`.
pub(super) unsafe fn node_pop(ctxt: &mut HtmlParserCtxt) {
    if ctxt.dispatch_sax {
        ctxt.current = unsafe { html_node_pop(ctxt.host) };
    } else {
        ctxt.node_tab.pop();
        ctxt.current = ctxt.node_tab.last().copied().unwrap_or(ptr::null_mut());
    }
}

/// libxml2 2.9.14 `xmlSplitQName` on an element name: the local part (the
/// prefix of an HTML element is dropped). A name whose local part cannot
/// start a name is a fatal namespace error.
fn split_qname(ctxt: &mut HtmlParserCtxt, fullname: &[u8]) -> Vec<u8> {
    if fullname.first() == Some(&b':') {
        return fullname.to_vec();
    }
    let Some(colon) = fullname.iter().position(|&c| c == b':') else {
        return fullname.to_vec();
    };
    let local = &fullname[colon + 1..];
    let Some(&c) = local.first() else {
        return fullname.to_vec();
    };
    if !(c.is_ascii_alphabetic() || c == b'_' || c == b':') {
        let first = core::str::from_utf8(local)
            .ok()
            .and_then(|s| s.chars().next())
            .map_or(u32::from(c), u32::from);
        let letter = unsafe {
            crate::libxml2::xml::chvalid::xmlIsBaseChar(first) != 0
                || crate::libxml2::xml::chvalid::xmlIsIdeographic(first) != 0
        };
        if !letter && first != u32::from(b'_') {
            let mut msg = b"Name ".to_vec();
            msg.extend_from_slice(fullname);
            msg.extend_from_slice(b" is not XML Namespace compliant\n");
            fatal_err(ctxt, XML_NS_ERR_QNAME, &msg);
        }
    }
    local.to_vec()
}

/// `xmlAddSibling`: `elem` after the last sibling of `cur`.
unsafe fn add_last_sibling(cur: *mut _xmlNode, elem: *mut _xmlNode) {
    let mut last = cur;
    while !unsafe { (*last).next }.is_null() {
        last = unsafe { (*last).next };
    }
    unsafe { tree::add_sibling(last, elem) };
}

/// Link a comment or processing instruction at the insertion point
/// (`xmlSAX2Comment`, `xmlSAX2ProcessingInstruction`).
unsafe fn link_misc(ctxt: &mut HtmlParserCtxt, node: *mut _xmlNode) {
    unsafe { (*node).line = node_line(ctxt) };
    let parent = ctxt.current;
    if parent.is_null() {
        if ctxt.doc.is_null() {
            unsafe { tree::free_node(node) };
        } else {
            unsafe { tree::add_child(ctxt.doc as *mut _xmlNode, node) };
        }
    } else if unsafe { (*parent).type_ } == XML_ELEMENT_NODE as c_int {
        unsafe { tree::add_child(parent, node) };
    } else {
        unsafe { add_last_sibling(parent, node) };
    }
}

/// libxml2 2.9.14 `xmlSAX2StartElement` on an HTML parser: the element is
/// the document's first child, or a child of the insertion point (with no
/// insertion point, of the document's first child: a sibling of it unless
/// it is an element), and becomes the insertion point. An attribute without
/// a value has none, except a boolean one, whose value is its name.
pub(super) unsafe fn sax2_start_element(
    ctxt: &mut HtmlParserCtxt,
    fullname: &[u8],
    attrs: &[HtmlAttr],
) {
    let doc = ctxt.doc;
    if doc.is_null() {
        return;
    }
    let mut parent = ctxt.current;
    let name = split_qname(ctxt, fullname);
    let node = unsafe { new_element_node(ptr::null_mut(), &name) };
    if node.is_null() {
        return;
    }
    if unsafe { (*doc).children }.is_null() {
        unsafe { tree::add_child(doc as *mut _xmlNode, node) };
    } else if parent.is_null() {
        parent = unsafe { (*doc).children };
    }
    unsafe { (*node).line = node_line(ctxt) };
    unsafe { node_push(ctxt, node) };
    if !parent.is_null() {
        if unsafe { (*parent).type_ } == XML_ELEMENT_NODE as c_int {
            unsafe { tree::add_child(parent, node) };
        } else {
            unsafe { add_last_sibling(parent, node) };
        }
    }
    for a in attrs {
        let value: Option<&[u8]> = if a.has_value {
            Some(&a.value)
        } else if is_boolean_attr(&a.name) {
            Some(&a.name)
        } else {
            None
        };
        let name_c = unsafe { bytes_to_xmlstr(&a.name) };
        if name_c.is_null() {
            continue;
        }
        match value {
            Some(v) => {
                let v_c = unsafe { bytes_to_xmlstr(v) };
                unsafe { tree::set_ns_prop(node, ptr::null_mut(), name_c, v_c) };
                if !v_c.is_null() {
                    unsafe { xmlFreeImpl(v_c as *mut c_void) };
                }
            }
            None => unsafe {
                tree::set_ns_prop(node, ptr::null_mut(), name_c, ptr::null());
            },
        }
        unsafe { xmlFreeImpl(name_c as *mut c_void) };
    }
}

/// `htmlIsBooleanAttr`.
fn is_boolean_attr(name: &[u8]) -> bool {
    const BOOLEAN: &[&[u8]] = &[
        b"checked",
        b"compact",
        b"declare",
        b"defer",
        b"disabled",
        b"ismap",
        b"multiple",
        b"nohref",
        b"noresize",
        b"noshade",
        b"nowrap",
        b"readonly",
        b"selected",
    ];
    BOOLEAN.iter().any(|b| b.eq_ignore_ascii_case(name))
}

/// `xmlSAX2EndElement`: the insertion point moves back up.
pub(super) unsafe fn sax2_end_element(ctxt: &mut HtmlParserCtxt) {
    unsafe { node_pop(ctxt) };
}

/// libxml2 2.9.14 `xmlSAX2Text`: character data joins the insertion
/// point's last child when that is of the same kind, else it is a new
/// child; with no insertion point it is dropped.
unsafe fn sax2_text(ctxt: &mut HtmlParserCtxt, s: &[u8], type_: c_int) {
    let node = ctxt.current;
    if node.is_null() || s.is_empty() {
        return;
    }
    let len = c_int::try_from(s.len()).unwrap_or(c_int::MAX);
    let last = unsafe { (*node).last };
    let coalesce = !last.is_null()
        && unsafe { (*last).type_ } == type_
        && (type_ != XML_TEXT_NODE as c_int
            || (!unsafe { (*last).name }.is_null()
                && unsafe { xmlstr_to_bytes((*last).name) } == b"text"));
    if coalesce {
        unsafe { tree::text_concat(last, s.as_ptr(), len) };
        return;
    }
    let new = if type_ == XML_TEXT_NODE as c_int {
        let n = unsafe { new_text_node(s) };
        if !n.is_null() {
            unsafe { (*n).line = node_line(ctxt) };
        }
        n
    } else {
        unsafe { tree::new_cdata_block(ctxt.doc, s.as_ptr(), len) }
    };
    if !new.is_null() {
        unsafe { tree::add_child(node, new) };
    }
}

/// `sax->comment`, gated on `disableSAX`.
pub(super) unsafe fn sax_comment(ctxt: &mut HtmlParserCtxt, text: &[u8]) {
    if ctxt.disable_sax {
        return;
    }
    if ctxt.dispatch_sax {
        unsafe { dispatch_comment(ctxt, text) };
        return;
    }
    let content = unsafe { bytes_to_xmlstr(text) };
    let node = unsafe { tree::new_comment(content) };
    unsafe { xmlFreeImpl(content as *mut c_void) };
    if !node.is_null() {
        unsafe { link_misc(ctxt, node) };
    }
}

/// `sax->processingInstruction`, gated on `disableSAX`.
pub(super) unsafe fn sax_pi(ctxt: &mut HtmlParserCtxt, target: &[u8], data: Option<&[u8]>) {
    if ctxt.disable_sax {
        return;
    }
    if ctxt.dispatch_sax {
        unsafe { dispatch_pi(ctxt, target, data) };
        return;
    }
    let t = unsafe { bytes_to_xmlstr(target) };
    let d = data.map_or(ptr::null_mut(), |d| unsafe { bytes_to_xmlstr(d) });
    let node = unsafe { tree::new_pi(t, d) };
    unsafe {
        xmlFreeImpl(t as *mut c_void);
        if !d.is_null() {
            xmlFreeImpl(d as *mut c_void);
        }
    }
    if !node.is_null() {
        unsafe { link_misc(ctxt, node) };
    }
}

/// `sax->internalSubset` (xmlSAX2InternalSubset): an HTML document keeps
/// the first DOCTYPE.
pub(super) unsafe fn sax_internal_subset(
    ctxt: &mut HtmlParserCtxt,
    name: Option<&[u8]>,
    public_id: Option<&[u8]>,
    system_id: Option<&[u8]>,
) {
    if ctxt.disable_sax {
        return;
    }
    if ctxt.dispatch_sax {
        unsafe { dispatch_doctype(ctxt, name, public_id, system_id) };
        return;
    }
    let doc = ctxt.doc;
    if doc.is_null() || !crate::libxml2::xml::dtd::get_int_subset(doc).is_null() {
        return;
    }
    let c = |v: Option<&[u8]>| v.map_or(ptr::null_mut(), |v| unsafe { bytes_to_xmlstr(v) });
    let (n, p, s) = (c(name), c(public_id), c(system_id));
    unsafe {
        crate::libxml2::xml::dtd::create_int_subset(doc, n, p, s);
        for v in [n, p, s] {
            if !v.is_null() {
                xmlFreeImpl(v as *mut c_void);
            }
        }
    }
}

// ─── tokens ────────────────────────────────────────────────────────────────

/// `htmlParseHTMLName`: a tag or attribute name, lower-cased.
fn parse_html_name(ctxt: &mut HtmlParserCtxt) -> Option<Vec<u8>> {
    let c = cur(ctxt);
    if !c.is_ascii_alphabetic() && c != b'_' && c != b':' && c != b'.' {
        return None;
    }
    let mut loc = Vec::new();
    while loc.len() < HTML_PARSER_BUFFER_SIZE {
        let c = cur(ctxt);
        if !(c.is_ascii_alphanumeric() || matches!(c, b':' | b'-' | b'_' | b'.')) {
            break;
        }
        loc.push(c.to_ascii_lowercase());
        next_char(ctxt);
    }
    Some(loc)
}

/// `htmlParseHTMLName_nonInvasive`: the tag name after the `<` at the
/// cursor, which stays where it is.
fn parse_html_name_non_invasive(ctxt: &HtmlParserCtxt) -> Option<Vec<u8>> {
    let c = nxt(ctxt, 1);
    if !c.is_ascii_alphabetic() && c != b'_' && c != b':' {
        return None;
    }
    let mut loc = Vec::new();
    while loc.len() < HTML_PARSER_BUFFER_SIZE {
        let c = nxt(ctxt, 1 + loc.len());
        if !(c.is_ascii_alphanumeric() || matches!(c, b':' | b'-' | b'_')) {
            break;
        }
        loc.push(c.to_ascii_lowercase());
    }
    Some(loc)
}

/// `htmlParseAttValue`.
fn parse_att_value(ctxt: &mut HtmlParserCtxt) -> Vec<u8> {
    let q = cur(ctxt);
    if q == b'"' || q == b'\'' {
        next_char(ctxt);
        let v = html_parse_html_attribute(ctxt, q);
        if cur(ctxt) == q {
            next_char(ctxt);
        } else {
            let msg: &[u8] = if q == b'"' {
                b"AttValue: \" expected\n"
            } else {
                b"AttValue: ' expected\n"
            };
            html_err(ctxt, XML_ERR_ATTRIBUTE_NOT_FINISHED, msg);
        }
        v
    } else {
        // That's an HTMLism, the attribute value may not be quoted.
        html_parse_html_attribute(ctxt, 0)
    }
}

/// `htmlParseAttribute`: a name and its value, if it has one.
fn parse_attribute(ctxt: &mut HtmlParserCtxt) -> Option<HtmlAttr> {
    let Some(name) = parse_html_name(ctxt) else {
        html_err(
            ctxt,
            XML_ERR_NAME_REQUIRED,
            b"error parsing attribute name\n",
        );
        return None;
    };
    skip_blanks(ctxt);
    let value = if cur(ctxt) == b'=' {
        next_char(ctxt);
        skip_blanks(ctxt);
        Some(parse_att_value(ctxt))
    } else {
        None
    };
    Some(HtmlAttr {
        name,
        has_value: value.is_some(),
        value: value.unwrap_or_default(),
        quoted: false,
    })
}

/// `IS_PUBIDCHAR_CH`.
const fn is_pubid_char(c: u8) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(
            c,
            0x20 | 0x0D
                | 0x0A
                | b'-'
                | b'\''
                | b'('
                | b')'
                | b'+'
                | b','
                | b'.'
                | b'/'
                | b':'
                | b'='
                | b'?'
                | b';'
                | b'!'
                | b'*'
                | b'#'
                | b'@'
                | b'$'
                | b'_'
                | b'%'
        )
}

/// `htmlParseSystemLiteral` and `htmlParsePubidLiteral`. The value is as
/// many bytes as characters were passed, as in C.
fn parse_literal(ctxt: &mut HtmlParserCtxt, pubid: bool) -> Option<Vec<u8>> {
    let what: &str = if pubid {
        "PubidLiteral"
    } else {
        "SystemLiteral"
    };
    let quote = cur(ctxt);
    if quote != b'"' && quote != b'\'' {
        let msg = format!("{what} \" or ' expected\n");
        html_err(ctxt, XML_ERR_LITERAL_NOT_STARTED, msg.as_bytes());
        return None;
    }
    next_char(ctxt);
    let start = ctxt.input_pos;
    let mut len = 0usize;
    let mut bad = false;
    while cur(ctxt) != 0 && cur(ctxt) != quote {
        let c = cur(ctxt);
        let ok = if pubid {
            is_pubid_char(c)
        } else {
            matches!(c, 0x9 | 0xA | 0xD) || c >= 0x20
        };
        if !ok {
            let msg = format!("Invalid char in {what} 0x{c:X}\n");
            html_err(ctxt, XML_ERR_INVALID_CHAR, msg.as_bytes());
            bad = true;
        }
        next_char(ctxt);
        len += 1;
    }
    if cur(ctxt) != quote {
        let msg = format!("Unfinished {what}\n");
        html_err(ctxt, XML_ERR_LITERAL_NOT_FINISHED, msg.as_bytes());
        return None;
    }
    next_char(ctxt);
    (!bad).then(|| (start..start + len).map(|i| ctxt.byte_at(i)).collect())
}

/// Whether `word` (upper case) is at the cursor, in any case.
fn at_word(ctxt: &HtmlParserCtxt, word: &[u8]) -> bool {
    word.iter().enumerate().all(|(i, &w)| upp(ctxt, i) == w)
}

/// `htmlParseExternalID`: the system and the public identifier.
fn parse_external_id(ctxt: &mut HtmlParserCtxt) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let mut uri = None;
    let mut public_id = None;
    if at_word(ctxt, b"SYSTEM") {
        skip(ctxt, 6);
        if !is_blank(cur(ctxt)) {
            html_err(
                ctxt,
                XML_ERR_SPACE_REQUIRED,
                b"Space required after 'SYSTEM'\n",
            );
        }
        skip_blanks(ctxt);
        uri = parse_literal(ctxt, false);
        if uri.is_none() {
            html_err(
                ctxt,
                XML_ERR_URI_REQUIRED,
                b"htmlParseExternalID: SYSTEM, no URI\n",
            );
        }
    } else if at_word(ctxt, b"PUBLIC") {
        skip(ctxt, 6);
        if !is_blank(cur(ctxt)) {
            html_err(
                ctxt,
                XML_ERR_SPACE_REQUIRED,
                b"Space required after 'PUBLIC'\n",
            );
        }
        skip_blanks(ctxt);
        public_id = parse_literal(ctxt, true);
        if public_id.is_none() {
            html_err(
                ctxt,
                XML_ERR_PUBID_REQUIRED,
                b"htmlParseExternalID: PUBLIC, no Public Identifier\n",
            );
        }
        skip_blanks(ctxt);
        if cur(ctxt) == b'"' || cur(ctxt) == b'\'' {
            uri = parse_literal(ctxt, false);
        }
    }
    (uri, public_id)
}

/// `htmlParseDocTypeDecl`, at `<!DOCTYPE`.
pub(super) unsafe fn parse_doctype_decl(ctxt: &mut HtmlParserCtxt) {
    skip(ctxt, 9);
    skip_blanks(ctxt);
    let name = html_parse_name(ctxt);
    if name.is_none() {
        html_err(
            ctxt,
            XML_ERR_NAME_REQUIRED,
            b"htmlParseDocTypeDecl : no DOCTYPE name !\n",
        );
    }
    skip_blanks(ctxt);
    let (uri, external_id) = parse_external_id(ctxt);
    skip_blanks(ctxt);
    if cur(ctxt) != b'>' {
        html_err(
            ctxt,
            XML_ERR_DOCTYPE_NOT_FINISHED,
            b"DOCTYPE improperly terminated\n",
        );
        // Ignore bogus content.
        while cur(ctxt) != 0 && cur(ctxt) != b'>' {
            next_char(ctxt);
        }
    }
    if cur(ctxt) == b'>' {
        next_char(ctxt);
    }
    unsafe {
        sax_internal_subset(
            ctxt,
            name.as_deref(),
            external_id.as_deref(),
            uri.as_deref(),
        );
    }
}

/// libxml2 2.9.14 `htmlParseComment`, at `<!--`: a comment ends at `-->`,
/// or, after an error, at `--!>`.
pub(super) unsafe fn parse_comment(ctxt: &mut HtmlParserCtxt) {
    if !at_comment(ctxt) {
        return;
    }
    skip(ctxt, 4);
    let mut buf: Vec<u8> = Vec::new();
    'parse: {
        let (mut q, mut ql) = cur_char(ctxt);
        if q == 0 {
            break 'parse;
        }
        next_l(ctxt, ql);
        let (mut r, mut rl) = cur_char(ctxt);
        if r == 0 {
            break 'parse;
        }
        next_l(ctxt, rl);
        let (mut c, mut l) = cur_char(ctxt);
        while c != 0 && (c != u32::from(b'>') || r != u32::from(b'-') || q != u32::from(b'-')) {
            next_l(ctxt, l);
            let (next, nl) = cur_char(ctxt);
            if q == u32::from(b'-')
                && r == u32::from(b'-')
                && c == u32::from(b'!')
                && next == u32::from(b'>')
            {
                html_err(
                    ctxt,
                    XML_ERR_COMMENT_NOT_FINISHED,
                    b"Comment incorrectly closed by '--!>'",
                );
                c = u32::from(b'>');
                break;
            }
            if html_is_char(q) {
                copy_buf(&mut buf, ql, q);
            } else {
                let msg = format!("Invalid char in comment 0x{q:X}\n");
                html_err(ctxt, XML_ERR_INVALID_CHAR, msg.as_bytes());
            }
            q = r;
            ql = rl;
            r = c;
            rl = l;
            c = next;
            l = nl;
        }
        if c == u32::from(b'>') {
            next_char(ctxt);
            unsafe { sax_comment(ctxt, &buf) };
            return;
        }
    }
    let mut msg = b"Comment not terminated \n<!--".to_vec();
    msg.extend_from_slice(&buf[..buf.len().min(50)]);
    msg.push(b'\n');
    html_err(ctxt, XML_ERR_COMMENT_NOT_FINISHED, &msg);
}

/// `htmlParsePI`, at `<?`.
unsafe fn parse_pi(ctxt: &mut HtmlParserCtxt) {
    if cur(ctxt) != b'<' || nxt(ctxt, 1) != b'?' {
        return;
    }
    next_char(ctxt);
    if let Some((target, data)) = html_parse_pi(ctxt) {
        unsafe { sax_pi(ctxt, &target, data.as_deref()) };
    }
}

/// libxml2 2.9.14 `htmlParseScript`: script or style content, up to `</`
/// and a letter (in recovery mode, up to the end tag of the element), as
/// CDATA.
unsafe fn parse_script(ctxt: &mut HtmlParserCtxt) {
    let mut buf: Vec<u8> = Vec::new();
    let (mut c, mut l) = cur_char(ctxt);
    while c != 0 {
        if c == u32::from(b'<') && nxt(ctxt, 1) == b'/' {
            if ctxt.options & HTML_PARSE_RECOVER != 0 {
                let name = cur_name(ctxt).unwrap_or_default();
                let at = (0..name.len())
                    .all(|i| nxt(ctxt, 2 + i).to_ascii_lowercase() == name[i].to_ascii_lowercase());
                if at {
                    break;
                }
                let mut msg = b"Element ".to_vec();
                msg.extend_from_slice(&name);
                msg.extend_from_slice(b" embeds close tag\n");
                html_err(ctxt, XML_ERR_TAG_NAME_MISMATCH, &msg);
            } else if nxt(ctxt, 2).is_ascii_alphabetic() {
                break;
            }
        }
        if html_is_char(c) {
            copy_buf(&mut buf, l, c);
        } else {
            let msg = format!("Invalid char in CDATA 0x{c:X}\n");
            html_err(ctxt, XML_ERR_INVALID_CHAR, msg.as_bytes());
        }
        if buf.len() >= HTML_PARSER_BIG_BUFFER_SIZE {
            unsafe { sax_cdata(ctxt, &buf) };
            buf.clear();
        }
        next_l(ctxt, l);
        (c, l) = cur_char(ctxt);
    }
    if !buf.is_empty() && !ctxt.disable_sax {
        unsafe { sax_cdata(ctxt, &buf) };
    }
}

/// Hand on a run of character data (htmlParseCharDataInternal): blanks
/// that can be ignored are characters with `keepBlanks`, ignorable
/// whitespace otherwise; other text may need an implied p first.
unsafe fn flush_char_data(ctxt: &mut HtmlParserCtxt, buf: &[u8]) {
    if ctxt.disable_sax {
        return;
    }
    if unsafe { are_blanks(ctxt, buf) } {
        if ctxt.options & (XML_PARSE_NOBLANKS as c_int) == 0 {
            unsafe { sax_characters(ctxt, buf) };
        } else {
            unsafe { sax_ignorable(ctxt, buf) };
        }
    } else {
        unsafe {
            check_paragraph(ctxt);
            sax_characters(ctxt, buf);
        }
    }
}

/// libxml2 2.9.14 `htmlParseCharData`: text up to `<`, `&` or the end.
pub(super) unsafe fn parse_char_data(ctxt: &mut HtmlParserCtxt) {
    let mut buf: Vec<u8> = Vec::new();
    let (mut c, mut l) = cur_char(ctxt);
    while c != u32::from(b'<') && c != u32::from(b'&') && c != 0 {
        if html_is_char(c) {
            copy_buf(&mut buf, l, c);
        } else {
            let msg = format!("Invalid char in CDATA 0x{c:X}\n");
            html_err(ctxt, XML_ERR_INVALID_CHAR, msg.as_bytes());
        }
        if buf.len() >= HTML_PARSER_BIG_BUFFER_SIZE {
            unsafe { flush_char_data(ctxt, &buf) };
            buf.clear();
        }
        next_l(ctxt, l);
        (c, l) = cur_char(ctxt);
    }
    if !buf.is_empty() {
        unsafe { flush_char_data(ctxt, &buf) };
    } else if c == 0 {
        // Loop detection.
        set_instate(ctxt, XML_PARSER_EOF);
    }
}

/// libxml2 2.9.14 `htmlParseReference`, at `&`.
pub(super) unsafe fn parse_reference(ctxt: &mut HtmlParserCtxt) {
    if cur(ctxt) != b'&' {
        return;
    }
    let mut out = Vec::new();
    if nxt(ctxt, 1) == b'#' {
        let c = html_parse_char_ref(ctxt);
        if c == 0 {
            return;
        }
        push_c_utf8(&mut out, c);
        unsafe {
            check_paragraph(ctxt);
            sax_characters(ctxt, &out);
        }
        return;
    }
    let (name, value) = html_parse_entity_ref(ctxt);
    unsafe { check_paragraph(ctxt) };
    match (name, value) {
        (None, _) => unsafe { sax_characters(ctxt, b"&") },
        (Some(name), None) => unsafe {
            sax_characters(ctxt, b"&");
            sax_characters(ctxt, &name);
        },
        (Some(_), Some(v)) => {
            push_c_utf8(&mut out, v);
            unsafe { sax_characters(ctxt, &out) };
        }
    }
}

/// libxml2 2.9.14 `htmlParseStartTag`, at `<`: -1 when there is no tag, 1
/// when the tag is a misplaced html, head or body, which is dropped (its
/// end tag is then dropped too), 0 when the element was started.
unsafe fn parse_start_tag(ctxt: &mut HtmlParserCtxt) -> c_int {
    if ctxt.instate == XML_PARSER_EOF || cur(ctxt) != b'<' {
        return -1;
    }
    next_char(ctxt);
    let Some(name) = parse_html_name(ctxt) else {
        html_err(
            ctxt,
            XML_ERR_NAME_REQUIRED,
            b"htmlParseStartTag: invalid element name\n",
        );
        // Dump the bogus tag like browsers do.
        while cur(ctxt) != 0 && cur(ctxt) != b'>' && ctxt.instate != XML_PARSER_EOF {
            next_char(ctxt);
        }
        return -1;
    };
    // Check for auto-closure of HTML elements, then for implied ones.
    unsafe {
        auto_close(ctxt, &name);
        check_implied(ctxt, &name);
    }
    // Avoid html at any level > 0, head at any level != 1 or any attempt
    // to recurse body.
    let mut discard = false;
    let misplaced = |ctxt: &mut HtmlParserCtxt, what: &str| {
        let msg = format!("htmlParseStartTag: misplaced <{what}> tag\n");
        html_err(ctxt, XML_HTML_STRUCURE_ERROR, msg.as_bytes());
        ctxt.depth += 1;
    };
    if !ctxt.name_tab.is_empty() && name == b"html" {
        misplaced(ctxt, "html");
        discard = true;
    }
    if ctxt.name_tab.len() != 1 && name == b"head" {
        misplaced(ctxt, "head");
        discard = true;
    }
    if name == b"body" {
        let open = ctxt.name_tab.iter().filter(|n| *n == b"body").count();
        for _ in 0..open {
            misplaced(ctxt, "body");
            discard = true;
        }
    }
    // The attributes, up to the end of the tag: (S Attribute)* S?
    skip_blanks(ctxt);
    let mut attrs: Vec<HtmlAttr> = Vec::new();
    while cur(ctxt) != 0 && cur(ctxt) != b'>' && (cur(ctxt) != b'/' || nxt(ctxt, 1) != b'>') {
        match parse_attribute(ctxt) {
            Some(attr) => {
                // At most one declaration of an attribute.
                if attrs.iter().any(|a| a.name == attr.name) {
                    let mut msg = b"Attribute ".to_vec();
                    msg.extend_from_slice(&attr.name);
                    msg.extend_from_slice(b" redefined\n");
                    html_err(ctxt, XML_ERR_ATTRIBUTE_REDEFINED, &msg);
                } else {
                    attrs.push(attr);
                }
            }
            None => {
                // Dump the bogus attribute string up to the next blank or
                // the end of the tag.
                while cur(ctxt) != 0
                    && !is_blank(cur(ctxt))
                    && cur(ctxt) != b'>'
                    && (cur(ctxt) != b'/' || nxt(ctxt, 1) != b'>')
                {
                    next_char(ctxt);
                }
            }
        }
        skip_blanks(ctxt);
    }
    if name == b"meta" && !attrs.is_empty() {
        html_check_meta(ctxt, &name, &attrs);
    }
    if !discard {
        name_push(ctxt, &name);
        unsafe { sax_start_element(ctxt, &name, &attrs) };
    }
    c_int::from(discard)
}

/// The end of an element named by an end tag (htmlParseEndTag after the
/// tag is read): true when the current element was closed.
pub(super) unsafe fn end_tag_named(ctxt: &mut HtmlParserCtxt, name: &[u8]) -> bool {
    // If we ignored misplaced tags in htmlParseStartTag don't pop them out
    // now.
    if ctxt.depth > 0 && matches!(name, b"html" | b"body" | b"head") {
        ctxt.depth -= 1;
        return false;
    }
    // An end tag for no open element is just an error.
    if !ctxt.name_tab.iter().any(|n| n == name) {
        let mut msg = b"Unexpected end tag : ".to_vec();
        msg.extend_from_slice(name);
        msg.push(b'\n');
        html_err(ctxt, XML_ERR_TAG_NAME_MISMATCH, &msg);
        return false;
    }
    unsafe { auto_close_on_close(ctxt, name) };
    if let Some(open) = ctxt.name_tab.last() {
        if open != name {
            let msg = mismatch_msg(name, &open.clone());
            html_err(ctxt, XML_ERR_TAG_NAME_MISMATCH, &msg);
        }
    }
    if cur_name_is(ctxt, name) {
        unsafe { sax_end_element(ctxt, name) };
        name_pop(ctxt);
        true
    } else {
        false
    }
}

/// libxml2 2.9.14 `htmlParseEndTag`, at `</`.
pub(super) unsafe fn parse_end_tag(ctxt: &mut HtmlParserCtxt) -> bool {
    if cur(ctxt) != b'<' || nxt(ctxt, 1) != b'/' {
        html_err(
            ctxt,
            XML_ERR_LTSLASH_REQUIRED,
            b"htmlParseEndTag: '</' not found\n",
        );
        return false;
    }
    skip(ctxt, 2);
    let Some(name) = parse_html_name(ctxt) else {
        return false;
    };
    // We should definitely be at the ending "S? '>'" part.
    skip_blanks(ctxt);
    if cur(ctxt) != b'>' {
        html_err(ctxt, XML_ERR_GT_REQUIRED, b"End tag : expected '>'\n");
        // Skip to next '>'.
        while cur(ctxt) != 0 && cur(ctxt) != b'>' {
            next_char(ctxt);
        }
    }
    if cur(ctxt) == b'>' {
        next_char(ctxt);
    }
    unsafe { end_tag_named(ctxt, &name) }
}

/// `htmlParserFinishElementParsing`.
unsafe fn finish_element_parsing(ctxt: &mut HtmlParserCtxt) {
    if cur(ctxt) == 0 {
        unsafe { auto_close_on_end(ctxt) };
    }
}

/// libxml2 2.9.14 `htmlParseElementInternal`, at `<` and a letter: the
/// start tag, ended at once when it is `/>` or the element is empty.
pub(super) unsafe fn parse_element_internal(ctxt: &mut HtmlParserCtxt) {
    if ctxt.instate == XML_PARSER_EOF {
        return;
    }
    let failed = unsafe { parse_start_tag(ctxt) };
    let name = cur_name(ctxt);
    let Some(name) = name.filter(|_| failed != -1) else {
        if cur(ctxt) == b'>' {
            next_char(ctxt);
        }
        return;
    };
    // Lookup the info for that element.
    let info = tag_desc(&name);
    if info.is_none() {
        let mut msg = b"Tag ".to_vec();
        msg.extend_from_slice(&name);
        msg.extend_from_slice(b" invalid\n");
        html_err(ctxt, XML_HTML_UNKNOWN_TAG, &msg);
    }
    // Check for an Empty Element labeled the XML/SGML way.
    if cur(ctxt) == b'/' && nxt(ctxt, 1) == b'>' {
        skip(ctxt, 2);
        unsafe { sax_end_element(ctxt, &name) };
        name_pop(ctxt);
        return;
    }
    if cur(ctxt) == b'>' {
        next_char(ctxt);
    } else {
        let mut msg = b"Couldn't find end of Start Tag ".to_vec();
        msg.extend_from_slice(&name);
        msg.push(b'\n');
        html_err(ctxt, XML_ERR_GT_REQUIRED, &msg);
        // End of parsing of this node.
        if cur_name_is(ctxt, &name) {
            unsafe { node_pop(ctxt) };
            name_pop(ctxt);
        }
        unsafe { finish_element_parsing(ctxt) };
        return;
    }
    // Check for an Empty Element from DTD definition.
    if info.is_some_and(|i| i.empty != 0) {
        unsafe { sax_end_element(ctxt, &name) };
        name_pop(ctxt);
    }
}

/// libxml2 2.9.14 `htmlParseContentInternal`: the content of the document,
/// to its end.
unsafe fn parse_content_internal(ctxt: &mut HtmlParserCtxt) {
    let mut current_node = cur_name(ctxt);
    let mut depth = ctxt.name_tab.len();
    loop {
        if ctxt.instate == XML_PARSER_EOF {
            break;
        }
        // Our tag or one of its parents or children is ending.
        if cur(ctxt) == b'<' && nxt(ctxt, 1) == b'/' {
            if unsafe { parse_end_tag(ctxt) }
                && (current_node.is_some() || ctxt.name_tab.is_empty())
            {
                current_node = cur_name(ctxt);
                depth = ctxt.name_tab.len();
            }
            continue;
        } else if cur(ctxt) == b'<'
            && (nxt(ctxt, 1).is_ascii_alphabetic() || nxt(ctxt, 1) == b'_' || nxt(ctxt, 1) == b':')
        {
            match parse_html_name_non_invasive(ctxt) {
                None => {
                    html_err(
                        ctxt,
                        XML_ERR_NAME_REQUIRED,
                        b"htmlParseStartTag: invalid element name\n",
                    );
                    unsafe { finish_element_parsing(ctxt) };
                    current_node = cur_name(ctxt);
                    depth = ctxt.name_tab.len();
                    continue;
                }
                Some(name) => {
                    if let Some(open) = ctxt.name_tab.last() {
                        if crate::libxml2::abi::exports_html::html_start_closes(open, &name) {
                            unsafe { auto_close(ctxt, &name) };
                            continue;
                        }
                    }
                }
            }
        }
        // Has this node been popped out during parsing of the next element?
        if !ctxt.name_tab.is_empty()
            && depth >= ctxt.name_tab.len()
            && current_node.as_deref() != ctxt.name_tab.last().map(Vec::as_slice)
        {
            unsafe { finish_element_parsing(ctxt) };
            current_node = cur_name(ctxt);
            depth = ctxt.name_tab.len();
            continue;
        }
        let in_script = matches!(current_node.as_deref(), Some(b"script" | b"style"));
        if cur(ctxt) != 0 && in_script {
            unsafe { parse_script(ctxt) };
        } else {
            // Sometimes DOCTYPE arrives in the middle of the document.
            if at_doctype(ctxt) {
                html_err(
                    ctxt,
                    XML_HTML_STRUCURE_ERROR,
                    b"Misplaced DOCTYPE declaration\n",
                );
                unsafe { parse_doctype_decl(ctxt) };
            }
            if at_comment(ctxt) {
                unsafe { parse_comment(ctxt) };
            } else if cur(ctxt) == b'<' && nxt(ctxt, 1) == b'?' {
                unsafe { parse_pi(ctxt) };
            } else if cur(ctxt) == b'<' && nxt(ctxt, 1).is_ascii_alphabetic() {
                unsafe { parse_element_internal(ctxt) };
                current_node = cur_name(ctxt);
                depth = ctxt.name_tab.len();
            } else if cur(ctxt) == b'<' {
                if !ctxt.disable_sax {
                    unsafe { sax_characters(ctxt, b"<") };
                }
                next_char(ctxt);
            } else if cur(ctxt) == b'&' {
                unsafe { parse_reference(ctxt) };
            } else if cur(ctxt) == 0 {
                unsafe { auto_close_on_end(ctxt) };
                break;
            } else {
                unsafe { parse_char_data(ctxt) };
            }
        }
    }
}

/// libxml2 2.9.14 `htmlParseDocument`, from the first byte: leading blanks
/// are skipped (nothing after them is "Document is empty"), then the
/// comments and processing instructions before a DOCTYPE, the DOCTYPE,
/// more of them, and the content. A document without a DOCTYPE gets the
/// HTML 4.0 Transitional one, unless `HTML_PARSE_NODEFDTD`.
pub(super) unsafe fn parse_document(ctxt: &mut HtmlParserCtxt) {
    ctxt.html_level = 1;
    skip_blanks(ctxt);
    if cur(ctxt) == 0 {
        html_err(ctxt, XML_ERR_DOCUMENT_EMPTY, b"Document is empty\n");
    }
    // Parse possible comments and PIs before any content.
    while at_comment(ctxt) || (cur(ctxt) == b'<' && nxt(ctxt, 1) == b'?') {
        unsafe {
            parse_comment(ctxt);
            parse_pi(ctxt);
        }
        skip_blanks(ctxt);
    }
    // Then possibly doc type declaration(s) and more Misc.
    if at_doctype(ctxt) {
        unsafe { parse_doctype_decl(ctxt) };
    }
    skip_blanks(ctxt);
    while at_comment(ctxt) || (cur(ctxt) == b'<' && nxt(ctxt, 1) == b'?') {
        unsafe {
            parse_comment(ctxt);
            parse_pi(ctxt);
        }
        skip_blanks(ctxt);
    }
    // Time to start parsing the tree itself.
    unsafe { parse_content_internal(ctxt) };
    if cur(ctxt) == 0 {
        unsafe { auto_close_on_end(ctxt) };
    }
    let doc = ctxt.doc;
    if ctxt.options & HTML_PARSE_NODEFDTD == 0
        && !doc.is_null()
        && crate::libxml2::xml::dtd::get_int_subset(doc).is_null()
    {
        unsafe {
            crate::libxml2::xml::dtd::create_int_subset(
                doc,
                c"html".as_ptr().cast(),
                c"-//W3C//DTD HTML 4.0 Transitional//EN".as_ptr().cast(),
                c"http://www.w3.org/TR/REC-html40/loose.dtd".as_ptr().cast(),
            );
        }
    }
}
