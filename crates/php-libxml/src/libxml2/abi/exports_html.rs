// Derived from libxml2 2.9.14 and 2.15.3 HTMLparser.c, HTMLtree.c and parserInternals.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_html.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! exports_html — HTML C ABI family (HTMLparser.h, HTMLtree.h, SAX2.h).
//!
//! Implements the 57 `html*` entry points of the libxml2 HTML subsystem
//! (family closure 11.1-I) with exact upstream signatures:
//!
//! - Parser contexts: `htmlNewParserCtxt`, `htmlNewSAXParserCtxt`,
//!   `htmlCreateMemoryParserCtxt`, `htmlCreatePushParserCtxt`,
//!   `htmlCtxtReset`, `htmlCtxtUseOptions`, `htmlCtxtParseDocument`,
//!   `htmlParseDocument`, `htmlParseChunk`, `htmlCtxtReadMemory/File/Fd/IO/Doc`,
//!   `htmlReadMemory/File/Fd/IO/Doc`, `htmlSAXParseDoc`, `htmlSAXParseFile`.
//! - Entities/encoding: `htmlEncodeEntities`, `htmlDecodeEntities`,
//!   `htmlEntityLookup`, `htmlEntityValueLookup`, `htmlGetMetaEncoding`,
//!   `htmlSetMetaEncoding`, `htmlIsBooleanAttr`, `htmlIsScriptAttribute`.
//! - Tree: `htmlNewDoc`, `htmlNewDocNoDtD`, `htmlDocDump`,
//!   `htmlDocDumpMemory(Format)`, `htmlDocContentDumpOutput(FormatOutput)`,
//!   `htmlNodeDump(File/FileFormat/Output/FormatOutput)`,
//!   `htmlSaveFile(Enc/Format)`.
//! - Element rules: `htmlAutoCloseTag`, `htmlElementAllowedHere`,
//!   `htmlElementStatusHere`, `htmlNodeStatus`, `htmlIsAutoClosed`,
//!   `htmlHandleOmittedElem`, `htmlInitAutoClose`, `htmlTagLookup`,
//!   `htmlAttrAllowed`.
//! - Misc: `htmlDefaultSAXHandlerInit`, `htmlParseElement`,
//!   `htmlParseEntityRef`, `htmlParseCharRef`.
//!
//! Semantics follow archaeology/libxml2-git (HTMLparser.c, HTMLtree.c,
//! SAX2.c, legacy.c). The document-parsing entry points wrap the internal
//! module `src/xml/html/mod.rs` (`parse_memory` / `parse_file` / `parse_doc` /
//! `serialize_node` / `new_doc*`), which is the oracle-verified engine used by
//! `xmllint --html`.
//!
//! The `htmlParserCtxt` type is opaque at this boundary (`*mut c_void`), but
//! every context IS a genuine `xmlParserCtxt`: each host allocation is a real
//! `_xmlParserCtxt` at offset 0 (C consumers read/write `sax`, `userData`,
//! `myDoc`, `html`, `options`, `wellFormed`, ... per the C header) followed
//! by the internal `HtmlParserCtxt` engine state, which C never sees.
//! Contexts created here are freed by the already-exported
//! `htmlFreeParserCtxt` (`crate::libxml2::xml::html::free_parser_ctxt`), which frees
//! the single host block. (R-00019x: the pre-Phase-14 contexts were a raw
//! private struct cast to `xmlParserCtxt*`; lxml's `c_ctxt->sax.startDocument`
//! write crashed on the mismatched layout — this host layout closes that
//! defect class.)
//!
//! # Upstream contract
//!
//! The parser and serializer follow libxml2 2.9.14, which php 8.5 runs on:
//! its `htmlParseDocument`, `html40ElementTable`, `htmlStartClose` and
//! `htmlNodeDumpFormatOutput`, with the `HTMLparser.h`/`HTMLtree.h`/`SAX2.h`
//! signatures; the 57 `html*` entry points mirror the oracle DSO export set
//! (R-000165 closed the html gaps in 11.1-X).
//!
//! # Conceptual behavior
//!
//! This module implements the HTML subsystem ABI: parser contexts and the
//! Read/Parse families, entity lookup and meta-encoding, tree construction and
//! serialization, and the element auto-close/omission rule tables. The
//! document-parsing entry points wrap the internal `src/xml/html/mod.rs`
//! engine that also powers `xmllint --html`.
//!
//! # Ownership & safety invariants
//!
//! HTML docs/contexts are caller-owned (freed with `htmlFreeDoc`/
//! `htmlFreeParserCtxt`); strings returned by entity/meta lookups are static or
//! doc-owned — borrowed, never freed by the caller. Contexts created here are
//! freed by `crate::libxml2::xml::html::free_parser_ctxt`, which touches only the fields
//! this module guarantees to lay out first.
//!
//! # Historical quirks & epochs
//!
//! E-007 (SEMANTIC_EPOCHS): libxml2 2.15.0 removed the formatting newlines
//! of the HTML dump; the 2.9.14 serializer ported here keeps them, as the C
//! library php 8.5 runs on does. SEC-0008 records CVE-2015-8242 (commit
//! `8fb4a770`, 2015-11-20, HTML
//! parser push-mode overread). The html tag/entity tables have been ABI-stable
//! since the 2.6 era.
//!
//! # Deliberate oddities
//!
//! `htmlElementAllowedHere` returns 1 unconditionally and `htmlInitAutoClose`/
//! `htmlDefaultSAXHandlerInit`/`htmlParseCharRef` are no-ops — all in the
//! R-000138 documented-no-op set because upstreams own 2.15 bodies are
//! constant/empty. Contexts are host allocations (a real `xmlParserCtxt` at
//! offset 0 plus the engine state) per R-00019x; there is deliberately no
//! standalone `_htmlParserCtxt` mirror because the C-visible prefix IS
//! `_xmlParserCtxt`.
//!
//! # Proving courts
//!
//! The CLI-XMLLINT HTML cases (the `html-dump` epoch case in
//! SEMANTIC_EPOCHS) and the DSO-LOADER/HEADER-COMPILE courts cover this
//! module; the html unit tests run under cargo test.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to take a later libxml2's HTML tables or
//! dump rules: elements HTML5 added, and the single-line dump of 2.15, are
//! visible in every `saveHTML()` php 8.5 users compare.
//! Another shortcut, dropping the auto-close rule tables, would break
//! `htmlAutoCloseTag` consumers that rely on the exact upstream element lists.

#![allow(
    missing_docs,
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals
)]
#![allow(unused_variables)]
#![allow(private_interfaces)]
#![allow(unused_assignments)]
#![allow(unused_unsafe)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

// SAFETY-SCOPE: EXPORT-HTML-MECHANICAL-001
// (11.1-Z.3 proof scope, classified-generated) — this module is the
// mechanical extern-"C" export surface: every `unsafe` block in it is
// the documented indirection/registry-access pattern whose validity
// rests on the upstream C contract, and the exported signatures are
// machine-measured by the ABI-FUNCTION-SIGNATURE and DSO-LOADER
// courts and the C-API differential probes. The safety contract of
// each export is stated in its own doc comment; this scope covers the
// mechanical wrappers' unsafe blocks.

use core::ffi::c_void;
use core::ptr;
use std::mem::size_of;
use std::os::raw::{c_char, c_int, c_uint};

use crate::libxml2::abi::allocator::{xmlFreeImpl, xmlMallocZero};
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlChar;
use crate::libxml2::abi::types::xmlCharEncoding;
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::xml::html;
use crate::libxml2::xml::io;
use crate::libxml2::xml::string::{c_strdup, xml_strndup, xmlstr_to_bytes};
use crate::libxml2::xml::tree;

// ═══════════════════════════════════════════════════════════════════════════════
// HTML parser options / status / error constants (HTMLparser.h)
// ═══════════════════════════════════════════════════════════════════════════════

const HTML_PARSE_RECOVER: c_int = 1 << 0;
const HTML_PARSE_NODEFDTD: c_int = 1 << 2;
const HTML_PARSE_NOERROR: c_int = 1 << 5;
const HTML_PARSE_NOWARNING: c_int = 1 << 6;
const HTML_PARSE_PEDANTIC: c_int = 1 << 7;
const HTML_PARSE_NOBLANKS: c_int = 1 << 8;
const HTML_PARSE_NONET: c_int = 1 << 11;
const HTML_PARSE_NOIMPLIED: c_int = 1 << 13;
const HTML_PARSE_COMPACT: c_int = 1 << 16;
const HTML_PARSE_HUGE: c_int = 1 << 19;
const HTML_PARSE_IGNORE_ENC: c_int = 1 << 21;
const HTML_PARSE_BIG_LINES: c_int = 1 << 22;
const HTML_PARSE_HTML5: c_int = 1 << 26;

/// Options that `htmlCtxtUseOptions` can only enable, never clear.
const HTML_OPTIONS_KEEP_MASK: c_int = HTML_PARSE_NODEFDTD
    | HTML_PARSE_NOERROR
    | HTML_PARSE_NOWARNING
    | HTML_PARSE_NOIMPLIED
    | HTML_PARSE_COMPACT
    | HTML_PARSE_HUGE
    | HTML_PARSE_IGNORE_ENC
    | HTML_PARSE_BIG_LINES;

/// All options the HTML parser recognizes (upstream `htmlCtxtSetOptionsInternal`).
const HTML_OPTIONS_ALL_MASK: c_int = HTML_PARSE_RECOVER
    | HTML_PARSE_HTML5
    | HTML_PARSE_NODEFDTD
    | HTML_PARSE_NOERROR
    | HTML_PARSE_NOWARNING
    | HTML_PARSE_PEDANTIC
    | HTML_PARSE_NOBLANKS
    | HTML_PARSE_NONET
    | HTML_PARSE_NOIMPLIED
    | HTML_PARSE_COMPACT
    | HTML_PARSE_HUGE
    | HTML_PARSE_IGNORE_ENC
    | HTML_PARSE_BIG_LINES;



/// HTML element data modes (include/private/html.h).
const DATA_NEUTRAL: c_int = 0;
const DATA_RCDATA: c_int = 1;
const DATA_RAWTEXT: c_int = 2;
const DATA_SCRIPT: c_int = 4;


// ═══════════════════════════════════════════════════════════════════════════════
// htmlElemDesc / htmlAttributeDesc mirrors (HTMLparser.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// Rust mirror of `struct _htmlElemDesc` (HTMLparser.h) with the upstream
/// field layout. Only `name`, `endTag`, `empty`, `isinline` and `desc` are
/// read by the exported functions; the deprecated pointer fields are kept
/// NULL for layout parity.
#[derive(Debug)]
#[repr(C)]
pub struct _htmlElemDesc {
    pub name: *const c_char,
    pub startTag: c_char,
    pub endTag: c_char,
    pub saveEndTag: c_char,
    pub empty: c_char,
    pub depr: c_char,
    pub dtd: c_char,
    pub isinline: c_char,
    pub desc: *const c_char,
    pub subelts: *const *const c_char,
    pub defaultsubelt: *const c_char,
    pub attrs_opt: *const *const c_char,
    pub attrs_depr: *const *const c_char,
    pub attrs_req: *const *const c_char,
    pub dataMode: c_int,
}

// SAFETY: the struct only contains pointers into static, immutable tables.
unsafe impl Sync for _htmlElemDesc {}
unsafe impl Send for _htmlElemDesc {}

/// Build a static `_htmlElemDesc` from the (name, startTag, endTag,
/// saveEndTag, empty, depr, dtd, isinline, desc, dataMode) tuple used by the
/// upstream `html40ElementTable`.
macro_rules! elem {
    ($name:literal, $startTag:expr, $endTag:expr, $saveEndTag:expr, $empty:expr, $depr:expr, $dtd:expr, $isinline:expr, $desc:literal, $dataMode:expr) => {
        _htmlElemDesc {
            name: concat!($name, "\0").as_ptr() as *const c_char,
            startTag: $startTag,
            endTag: $endTag,
            saveEndTag: $saveEndTag,
            empty: $empty,
            depr: $depr,
            dtd: $dtd,
            isinline: $isinline,
            desc: concat!($desc, "\0").as_ptr() as *const c_char,
            subelts: ptr::null(),
            defaultsubelt: ptr::null(),
            attrs_opt: ptr::null(),
            attrs_depr: ptr::null(),
            attrs_req: ptr::null(),
            dataMode: $dataMode,
        }
    };
}

/// The HTML 4.01 element table: libxml2 2.9.14 HTMLparser.c
/// `html40ElementTable` (92 elements; the HTML5 void and raw-text elements
/// later versions added are unknown tags there).
static HTML40_ELEMENTS: &[_htmlElemDesc] = &[
    elem!("a", 0, 0, 0, 0, 0, 0, 1, "anchor ", DATA_NEUTRAL),
    elem!(
        "abbr",
        0,
        0,
        0,
        0,
        0,
        0,
        1,
        "abbreviated form",
        DATA_NEUTRAL
    ),
    elem!("acronym", 0, 0, 0, 0, 0, 0, 1, "", DATA_NEUTRAL),
    elem!(
        "address",
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        "information on author ",
        DATA_NEUTRAL
    ),
    elem!("applet", 0, 0, 0, 0, 1, 1, 2, "java applet ", DATA_NEUTRAL),
    elem!(
        "area",
        0,
        2,
        2,
        1,
        0,
        0,
        0,
        "client-side image map area ",
        DATA_NEUTRAL
    ),
    elem!("b", 0, 3, 0, 0, 0, 0, 1, "bold text style", DATA_NEUTRAL),
    elem!(
        "base",
        0,
        2,
        2,
        1,
        0,
        0,
        0,
        "document base uri ",
        DATA_NEUTRAL
    ),
    elem!(
        "basefont",
        0,
        2,
        2,
        1,
        1,
        1,
        1,
        "base font size ",
        DATA_NEUTRAL
    ),
    elem!(
        "bdo",
        0,
        0,
        0,
        0,
        0,
        0,
        1,
        "i18n bidi over-ride ",
        DATA_NEUTRAL
    ),
    elem!("big", 0, 3, 0, 0, 0, 0, 1, "large text style", DATA_NEUTRAL),
    elem!(
        "blockquote",
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        "long quotation ",
        DATA_NEUTRAL
    ),
    elem!("body", 1, 1, 0, 0, 0, 0, 0, "document body ", DATA_NEUTRAL),
    elem!(
        "br",
        0,
        2,
        2,
        1,
        0,
        0,
        1,
        "forced line break ",
        DATA_NEUTRAL
    ),
    elem!("button", 0, 0, 0, 0, 0, 0, 2, "push button ", DATA_NEUTRAL),
    elem!(
        "caption",
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        "table caption ",
        DATA_NEUTRAL
    ),
    elem!(
        "center",
        0,
        3,
        0,
        0,
        1,
        1,
        0,
        "shorthand for div align=center ",
        DATA_NEUTRAL
    ),
    elem!("cite", 0, 0, 0, 0, 0, 0, 1, "citation", DATA_NEUTRAL),
    elem!(
        "code",
        0,
        0,
        0,
        0,
        0,
        0,
        1,
        "computer code fragment",
        DATA_NEUTRAL
    ),
    elem!("col", 0, 2, 2, 1, 0, 0, 0, "table column ", DATA_NEUTRAL),
    elem!(
        "colgroup",
        0,
        1,
        0,
        0,
        0,
        0,
        0,
        "table column group ",
        DATA_NEUTRAL
    ),
    elem!(
        "dd",
        0,
        1,
        0,
        0,
        0,
        0,
        0,
        "definition description ",
        DATA_NEUTRAL
    ),
    elem!("del", 0, 0, 0, 0, 0, 0, 2, "deleted text ", DATA_NEUTRAL),
    elem!(
        "dfn",
        0,
        0,
        0,
        0,
        0,
        0,
        1,
        "instance definition",
        DATA_NEUTRAL
    ),
    elem!("dir", 0, 0, 0, 0, 1, 1, 0, "directory list", DATA_NEUTRAL),
    elem!(
        "div",
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        "generic language/style container",
        DATA_NEUTRAL
    ),
    elem!("dl", 0, 0, 0, 0, 0, 0, 0, "definition list ", DATA_NEUTRAL),
    elem!("dt", 0, 1, 0, 0, 0, 0, 0, "definition term ", DATA_NEUTRAL),
    elem!("em", 0, 3, 0, 0, 0, 0, 1, "emphasis", DATA_NEUTRAL),
    elem!(
        "embed",
        0,
        1,
        0,
        0,
        1,
        1,
        1,
        "generic embedded object ",
        DATA_NEUTRAL
    ),
    elem!(
        "fieldset",
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        "form control group ",
        DATA_NEUTRAL
    ),
    elem!(
        "font",
        0,
        3,
        0,
        0,
        1,
        1,
        1,
        "local change to font ",
        DATA_NEUTRAL
    ),
    elem!(
        "form",
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        "interactive form ",
        DATA_NEUTRAL
    ),
    elem!("frame", 0, 2, 2, 1, 0, 2, 0, "subwindow ", DATA_NEUTRAL),
    elem!(
        "frameset",
        0,
        0,
        0,
        0,
        0,
        2,
        0,
        "window subdivision",
        DATA_NEUTRAL
    ),
    elem!("h1", 0, 0, 0, 0, 0, 0, 0, "heading ", DATA_NEUTRAL),
    elem!("h2", 0, 0, 0, 0, 0, 0, 0, "heading ", DATA_NEUTRAL),
    elem!("h3", 0, 0, 0, 0, 0, 0, 0, "heading ", DATA_NEUTRAL),
    elem!("h4", 0, 0, 0, 0, 0, 0, 0, "heading ", DATA_NEUTRAL),
    elem!("h5", 0, 0, 0, 0, 0, 0, 0, "heading ", DATA_NEUTRAL),
    elem!("h6", 0, 0, 0, 0, 0, 0, 0, "heading ", DATA_NEUTRAL),
    elem!("head", 1, 1, 0, 0, 0, 0, 0, "document head ", DATA_NEUTRAL),
    elem!("hr", 0, 2, 2, 1, 0, 0, 0, "horizontal rule ", DATA_NEUTRAL),
    elem!(
        "html",
        1,
        1,
        0,
        0,
        0,
        0,
        0,
        "document root element ",
        DATA_NEUTRAL
    ),
    elem!("i", 0, 3, 0, 0, 0, 0, 1, "italic text style", DATA_NEUTRAL),
    elem!(
        "iframe",
        0,
        0,
        0,
        0,
        0,
        1,
        2,
        "inline subwindow ",
        DATA_RAWTEXT
    ),
    elem!("img", 0, 2, 2, 1, 0, 0, 1, "embedded image ", DATA_NEUTRAL),
    elem!("input", 0, 2, 2, 1, 0, 0, 1, "form control ", DATA_NEUTRAL),
    elem!("ins", 0, 0, 0, 0, 0, 0, 2, "inserted text", DATA_NEUTRAL),
    elem!(
        "isindex",
        0,
        2,
        2,
        1,
        1,
        1,
        0,
        "single line prompt ",
        DATA_NEUTRAL
    ),
    elem!(
        "kbd",
        0,
        0,
        0,
        0,
        0,
        0,
        1,
        "text to be entered by the user",
        DATA_NEUTRAL
    ),
    elem!(
        "label",
        0,
        0,
        0,
        0,
        0,
        0,
        1,
        "form field label text ",
        DATA_NEUTRAL
    ),
    elem!(
        "legend",
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        "fieldset legend ",
        DATA_NEUTRAL
    ),
    elem!("li", 0, 1, 1, 0, 0, 0, 0, "list item ", DATA_NEUTRAL),
    elem!(
        "link",
        0,
        2,
        2,
        1,
        0,
        0,
        0,
        "a media-independent link ",
        DATA_NEUTRAL
    ),
    elem!(
        "map",
        0,
        0,
        0,
        0,
        0,
        0,
        2,
        "client-side image map ",
        DATA_NEUTRAL
    ),
    elem!("menu", 0, 0, 0, 0, 1, 1, 0, "menu list ", DATA_NEUTRAL),
    elem!(
        "meta",
        0,
        2,
        2,
        1,
        0,
        0,
        0,
        "generic metainformation ",
        DATA_NEUTRAL
    ),
    elem!(
        "noframes",
        0,
        0,
        0,
        0,
        0,
        2,
        0,
        "alternate content container for non frame-based rendering ",
        DATA_RAWTEXT
    ),
    elem!(
        "noscript",
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        "alternate content container for non script-based rendering ",
        DATA_NEUTRAL
    ),
    elem!(
        "object",
        0,
        0,
        0,
        0,
        0,
        0,
        2,
        "generic embedded object ",
        DATA_NEUTRAL
    ),
    elem!("ol", 0, 0, 0, 0, 0, 0, 0, "ordered list ", DATA_NEUTRAL),
    elem!(
        "optgroup",
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        "option group ",
        DATA_NEUTRAL
    ),
    elem!(
        "option",
        0,
        1,
        0,
        0,
        0,
        0,
        0,
        "selectable choice ",
        DATA_NEUTRAL
    ),
    elem!("p", 0, 1, 0, 0, 0, 0, 0, "paragraph ", DATA_NEUTRAL),
    elem!(
        "param",
        0,
        2,
        2,
        1,
        0,
        0,
        0,
        "named property value ",
        DATA_NEUTRAL
    ),
    elem!(
        "pre",
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        "preformatted text ",
        DATA_NEUTRAL
    ),
    elem!(
        "q",
        0,
        0,
        0,
        0,
        0,
        0,
        1,
        "short inline quotation ",
        DATA_NEUTRAL
    ),
    elem!(
        "s",
        0,
        3,
        0,
        0,
        1,
        1,
        1,
        "strike-through text style",
        DATA_NEUTRAL
    ),
    elem!(
        "samp",
        0,
        0,
        0,
        0,
        0,
        0,
        1,
        "sample program output, scripts, etc.",
        DATA_NEUTRAL
    ),
    elem!(
        "script",
        0,
        0,
        0,
        0,
        0,
        0,
        2,
        "script statements ",
        DATA_SCRIPT
    ),
    elem!(
        "select",
        0,
        0,
        0,
        0,
        0,
        0,
        1,
        "option selector ",
        DATA_NEUTRAL
    ),
    elem!(
        "small",
        0,
        3,
        0,
        0,
        0,
        0,
        1,
        "small text style",
        DATA_NEUTRAL
    ),
    elem!(
        "span",
        0,
        0,
        0,
        0,
        0,
        0,
        1,
        "generic language/style container ",
        DATA_NEUTRAL
    ),
    elem!(
        "strike",
        0,
        3,
        0,
        0,
        1,
        1,
        1,
        "strike-through text",
        DATA_NEUTRAL
    ),
    elem!(
        "strong",
        0,
        3,
        0,
        0,
        0,
        0,
        1,
        "strong emphasis",
        DATA_NEUTRAL
    ),
    elem!("style", 0, 0, 0, 0, 0, 0, 0, "style info ", DATA_RAWTEXT),
    elem!("sub", 0, 3, 0, 0, 0, 0, 1, "subscript", DATA_NEUTRAL),
    elem!("sup", 0, 3, 0, 0, 0, 0, 1, "superscript ", DATA_NEUTRAL),
    elem!("table", 0, 0, 0, 0, 0, 0, 0, "", DATA_NEUTRAL),
    elem!("tbody", 1, 0, 0, 0, 0, 0, 0, "table body ", DATA_NEUTRAL),
    elem!("td", 0, 0, 0, 0, 0, 0, 0, "table data cell", DATA_NEUTRAL),
    elem!(
        "textarea",
        0,
        0,
        0,
        0,
        0,
        0,
        1,
        "multi-line text field ",
        DATA_RCDATA
    ),
    elem!("tfoot", 0, 1, 0, 0, 0, 0, 0, "table footer ", DATA_NEUTRAL),
    elem!("th", 0, 1, 0, 0, 0, 0, 0, "table header cell", DATA_NEUTRAL),
    elem!("thead", 0, 1, 0, 0, 0, 0, 0, "table header ", DATA_NEUTRAL),
    elem!("title", 0, 0, 0, 0, 0, 0, 0, "document title ", DATA_RCDATA),
    elem!("tr", 0, 0, 0, 0, 0, 0, 0, "table row ", DATA_NEUTRAL),
    elem!(
        "tt",
        0,
        3,
        0,
        0,
        0,
        0,
        1,
        "teletype or monospaced text style",
        DATA_NEUTRAL
    ),
    elem!(
        "u",
        0,
        3,
        0,
        0,
        1,
        1,
        1,
        "underlined text style",
        DATA_NEUTRAL
    ),
    elem!("ul", 0, 0, 0, 0, 0, 0, 0, "unordered list ", DATA_NEUTRAL),
    elem!(
        "var",
        0,
        0,
        0,
        0,
        0,
        0,
        1,
        "instance of a variable or program argument",
        DATA_NEUTRAL
    ),
];

/// The `html40ElementTable` entry of `name`, in any case: a binary search
/// of the table, sorted by name, as `htmlTagLookup` does with
/// `xmlStrcasecmp`.
pub(crate) fn html_tag_desc(name: &[u8]) -> Option<&'static _htmlElemDesc> {
    HTML40_ELEMENTS
        .binary_search_by(|e| {
            // SAFETY: the table's names are static NUL-terminated strings.
            let en = unsafe { core::ffi::CStr::from_ptr(e.name) }.to_bytes();
            en.iter()
                .copied()
                .cmp(name.iter().map(u8::to_ascii_lowercase))
        })
        .ok()
        .map(|i| &HTML40_ELEMENTS[i])
}


// ═══════════════════════════════════════════════════════════════════════════════
// HTML entity table (HTMLparser.c html40EntitiesTable)
// ═══════════════════════════════════════════════════════════════════════════════

/// Rust mirror of `struct _htmlEntityDesc` (HTMLparser.h).
#[derive(Debug)]
#[repr(C)]
pub struct _htmlEntityDesc {
    pub value: c_uint,
    pub name: *const c_char,
    pub desc: *const c_char,
}

// SAFETY: the struct only contains pointers into static, immutable tables.
unsafe impl Sync for _htmlEntityDesc {}
unsafe impl Send for _htmlEntityDesc {}

/// Build a static `_htmlEntityDesc`.
macro_rules! ent {
    ($value:expr, $name:literal, $desc:literal) => {
        _htmlEntityDesc {
            value: $value,
            name: concat!($name, "\0").as_ptr() as *const c_char,
            desc: concat!($desc, "\0").as_ptr() as *const c_char,
        }
    };
}

/// The HTML 4.0 predefined entities table, faithfully ported from
/// archaeology/libxml2-git/HTMLparser.c `html40EntitiesTable` (sorted by
/// value, matching upstream).
static HTML40_ENTITIES: &[_htmlEntityDesc] = &[
    ent!(34, "quot", "quotation mark = APL quote, U+0022 ISOnum"),
    ent!(38, "amp", "ampersand, U+0026 ISOnum"),
    ent!(39, "apos", "single quote"),
    ent!(60, "lt", "less-than sign, U+003C ISOnum"),
    ent!(62, "gt", "greater-than sign, U+003E ISOnum"),
    ent!(
        160,
        "nbsp",
        "no-break space = non-breaking space, U+00A0 ISOnum"
    ),
    ent!(161, "iexcl", "inverted exclamation mark, U+00A1 ISOnum"),
    ent!(162, "cent", "cent sign, U+00A2 ISOnum"),
    ent!(163, "pound", "pound sign, U+00A3 ISOnum"),
    ent!(164, "curren", "currency sign, U+00A4 ISOnum"),
    ent!(165, "yen", "yen sign = yuan sign, U+00A5 ISOnum"),
    ent!(
        166,
        "brvbar",
        "broken bar = broken vertical bar, U+00A6 ISOnum"
    ),
    ent!(167, "sect", "section sign, U+00A7 ISOnum"),
    ent!(168, "uml", "diaeresis = spacing diaeresis, U+00A8 ISOdia"),
    ent!(169, "copy", "copyright sign, U+00A9 ISOnum"),
    ent!(170, "ordf", "feminine ordinal indicator, U+00AA ISOnum"),
    ent!(
        171,
        "laquo",
        "left-pointing double angle quotation mark = left pointing guillemet, U+00AB ISOnum"
    ),
    ent!(172, "not", "not sign, U+00AC ISOnum"),
    ent!(
        173,
        "shy",
        "soft hyphen = discretionary hyphen, U+00AD ISOnum"
    ),
    ent!(
        174,
        "reg",
        "registered sign = registered trade mark sign, U+00AE ISOnum"
    ),
    ent!(
        175,
        "macr",
        "macron = spacing macron = overline = APL overbar, U+00AF ISOdia"
    ),
    ent!(176, "deg", "degree sign, U+00B0 ISOnum"),
    ent!(
        177,
        "plusmn",
        "plus-minus sign = plus-or-minus sign, U+00B1 ISOnum"
    ),
    ent!(
        178,
        "sup2",
        "superscript two = superscript digit two = squared, U+00B2 ISOnum"
    ),
    ent!(
        179,
        "sup3",
        "superscript three = superscript digit three = cubed, U+00B3 ISOnum"
    ),
    ent!(180, "acute", "acute accent = spacing acute, U+00B4 ISOdia"),
    ent!(181, "micro", "micro sign, U+00B5 ISOnum"),
    ent!(182, "para", "pilcrow sign = paragraph sign, U+00B6 ISOnum"),
    ent!(
        183,
        "middot",
        "middle dot = Georgian comma Greek middle dot, U+00B7 ISOnum"
    ),
    ent!(184, "cedil", "cedilla = spacing cedilla, U+00B8 ISOdia"),
    ent!(
        185,
        "sup1",
        "superscript one = superscript digit one, U+00B9 ISOnum"
    ),
    ent!(186, "ordm", "masculine ordinal indicator, U+00BA ISOnum"),
    ent!(
        187,
        "raquo",
        "right-pointing double angle quotation mark right pointing guillemet, U+00BB ISOnum"
    ),
    ent!(
        188,
        "frac14",
        "vulgar fraction one quarter = fraction one quarter, U+00BC ISOnum"
    ),
    ent!(
        189,
        "frac12",
        "vulgar fraction one half = fraction one half, U+00BD ISOnum"
    ),
    ent!(
        190,
        "frac34",
        "vulgar fraction three quarters = fraction three quarters, U+00BE ISOnum"
    ),
    ent!(
        191,
        "iquest",
        "inverted question mark = turned question mark, U+00BF ISOnum"
    ),
    ent!(
        192,
        "Agrave",
        "latin capital letter A with grave = latin capital letter A grave, U+00C0 ISOlat1"
    ),
    ent!(
        193,
        "Aacute",
        "latin capital letter A with acute, U+00C1 ISOlat1"
    ),
    ent!(
        194,
        "Acirc",
        "latin capital letter A with circumflex, U+00C2 ISOlat1"
    ),
    ent!(
        195,
        "Atilde",
        "latin capital letter A with tilde, U+00C3 ISOlat1"
    ),
    ent!(
        196,
        "Auml",
        "latin capital letter A with diaeresis, U+00C4 ISOlat1"
    ),
    ent!(
        197,
        "Aring",
        "latin capital letter A with ring above = latin capital letter A ring, U+00C5 ISOlat1"
    ),
    ent!(
        198,
        "AElig",
        "latin capital letter AE = latin capital ligature AE, U+00C6 ISOlat1"
    ),
    ent!(
        199,
        "Ccedil",
        "latin capital letter C with cedilla, U+00C7 ISOlat1"
    ),
    ent!(
        200,
        "Egrave",
        "latin capital letter E with grave, U+00C8 ISOlat1"
    ),
    ent!(
        201,
        "Eacute",
        "latin capital letter E with acute, U+00C9 ISOlat1"
    ),
    ent!(
        202,
        "Ecirc",
        "latin capital letter E with circumflex, U+00CA ISOlat1"
    ),
    ent!(
        203,
        "Euml",
        "latin capital letter E with diaeresis, U+00CB ISOlat1"
    ),
    ent!(
        204,
        "Igrave",
        "latin capital letter I with grave, U+00CC ISOlat1"
    ),
    ent!(
        205,
        "Iacute",
        "latin capital letter I with acute, U+00CD ISOlat1"
    ),
    ent!(
        206,
        "Icirc",
        "latin capital letter I with circumflex, U+00CE ISOlat1"
    ),
    ent!(
        207,
        "Iuml",
        "latin capital letter I with diaeresis, U+00CF ISOlat1"
    ),
    ent!(208, "ETH", "latin capital letter ETH, U+00D0 ISOlat1"),
    ent!(
        209,
        "Ntilde",
        "latin capital letter N with tilde, U+00D1 ISOlat1"
    ),
    ent!(
        210,
        "Ograve",
        "latin capital letter O with grave, U+00D2 ISOlat1"
    ),
    ent!(
        211,
        "Oacute",
        "latin capital letter O with acute, U+00D3 ISOlat1"
    ),
    ent!(
        212,
        "Ocirc",
        "latin capital letter O with circumflex, U+00D4 ISOlat1"
    ),
    ent!(
        213,
        "Otilde",
        "latin capital letter O with tilde, U+00D5 ISOlat1"
    ),
    ent!(
        214,
        "Ouml",
        "latin capital letter O with diaeresis, U+00D6 ISOlat1"
    ),
    ent!(215, "times", "multiplication sign, U+00D7 ISOnum"),
    ent!(
        216,
        "Oslash",
        "latin capital letter O with stroke latin capital letter O slash, U+00D8 ISOlat1"
    ),
    ent!(
        217,
        "Ugrave",
        "latin capital letter U with grave, U+00D9 ISOlat1"
    ),
    ent!(
        218,
        "Uacute",
        "latin capital letter U with acute, U+00DA ISOlat1"
    ),
    ent!(
        219,
        "Ucirc",
        "latin capital letter U with circumflex, U+00DB ISOlat1"
    ),
    ent!(
        220,
        "Uuml",
        "latin capital letter U with diaeresis, U+00DC ISOlat1"
    ),
    ent!(
        221,
        "Yacute",
        "latin capital letter Y with acute, U+00DD ISOlat1"
    ),
    ent!(222, "THORN", "latin capital letter THORN, U+00DE ISOlat1"),
    ent!(
        223,
        "szlig",
        "latin small letter sharp s = ess-zed, U+00DF ISOlat1"
    ),
    ent!(
        224,
        "agrave",
        "latin small letter a with grave = latin small letter a grave, U+00E0 ISOlat1"
    ),
    ent!(
        225,
        "aacute",
        "latin small letter a with acute, U+00E1 ISOlat1"
    ),
    ent!(
        226,
        "acirc",
        "latin small letter a with circumflex, U+00E2 ISOlat1"
    ),
    ent!(
        227,
        "atilde",
        "latin small letter a with tilde, U+00E3 ISOlat1"
    ),
    ent!(
        228,
        "auml",
        "latin small letter a with diaeresis, U+00E4 ISOlat1"
    ),
    ent!(
        229,
        "aring",
        "latin small letter a with ring above = latin small letter a ring, U+00E5 ISOlat1"
    ),
    ent!(
        230,
        "aelig",
        "latin small letter ae = latin small ligature ae, U+00E6 ISOlat1"
    ),
    ent!(
        231,
        "ccedil",
        "latin small letter c with cedilla, U+00E7 ISOlat1"
    ),
    ent!(
        232,
        "egrave",
        "latin small letter e with grave, U+00E8 ISOlat1"
    ),
    ent!(
        233,
        "eacute",
        "latin small letter e with acute, U+00E9 ISOlat1"
    ),
    ent!(
        234,
        "ecirc",
        "latin small letter e with circumflex, U+00EA ISOlat1"
    ),
    ent!(
        235,
        "euml",
        "latin small letter e with diaeresis, U+00EB ISOlat1"
    ),
    ent!(
        236,
        "igrave",
        "latin small letter i with grave, U+00EC ISOlat1"
    ),
    ent!(
        237,
        "iacute",
        "latin small letter i with acute, U+00ED ISOlat1"
    ),
    ent!(
        238,
        "icirc",
        "latin small letter i with circumflex, U+00EE ISOlat1"
    ),
    ent!(
        239,
        "iuml",
        "latin small letter i with diaeresis, U+00EF ISOlat1"
    ),
    ent!(240, "eth", "latin small letter eth, U+00F0 ISOlat1"),
    ent!(
        241,
        "ntilde",
        "latin small letter n with tilde, U+00F1 ISOlat1"
    ),
    ent!(
        242,
        "ograve",
        "latin small letter o with grave, U+00F2 ISOlat1"
    ),
    ent!(
        243,
        "oacute",
        "latin small letter o with acute, U+00F3 ISOlat1"
    ),
    ent!(
        244,
        "ocirc",
        "latin small letter o with circumflex, U+00F4 ISOlat1"
    ),
    ent!(
        245,
        "otilde",
        "latin small letter o with tilde, U+00F5 ISOlat1"
    ),
    ent!(
        246,
        "ouml",
        "latin small letter o with diaeresis, U+00F6 ISOlat1"
    ),
    ent!(247, "divide", "division sign, U+00F7 ISOnum"),
    ent!(
        248,
        "oslash",
        "latin small letter o with stroke, = latin small letter o slash, U+00F8 ISOlat1"
    ),
    ent!(
        249,
        "ugrave",
        "latin small letter u with grave, U+00F9 ISOlat1"
    ),
    ent!(
        250,
        "uacute",
        "latin small letter u with acute, U+00FA ISOlat1"
    ),
    ent!(
        251,
        "ucirc",
        "latin small letter u with circumflex, U+00FB ISOlat1"
    ),
    ent!(
        252,
        "uuml",
        "latin small letter u with diaeresis, U+00FC ISOlat1"
    ),
    ent!(
        253,
        "yacute",
        "latin small letter y with acute, U+00FD ISOlat1"
    ),
    ent!(
        254,
        "thorn",
        "latin small letter thorn with, U+00FE ISOlat1"
    ),
    ent!(
        255,
        "yuml",
        "latin small letter y with diaeresis, U+00FF ISOlat1"
    ),
    ent!(338, "OElig", "latin capital ligature OE, U+0152 ISOlat2"),
    ent!(339, "oelig", "latin small ligature oe, U+0153 ISOlat2"),
    ent!(
        352,
        "Scaron",
        "latin capital letter S with caron, U+0160 ISOlat2"
    ),
    ent!(
        353,
        "scaron",
        "latin small letter s with caron, U+0161 ISOlat2"
    ),
    ent!(
        376,
        "Yuml",
        "latin capital letter Y with diaeresis, U+0178 ISOlat2"
    ),
    ent!(
        402,
        "fnof",
        "latin small f with hook = function = florin, U+0192 ISOtech"
    ),
    ent!(
        710,
        "circ",
        "modifier letter circumflex accent, U+02C6 ISOpub"
    ),
    ent!(732, "tilde", "small tilde, U+02DC ISOdia"),
    ent!(913, "Alpha", "greek capital letter alpha, U+0391"),
    ent!(914, "Beta", "greek capital letter beta, U+0392"),
    ent!(915, "Gamma", "greek capital letter gamma, U+0393 ISOgrk3"),
    ent!(916, "Delta", "greek capital letter delta, U+0394 ISOgrk3"),
    ent!(917, "Epsilon", "greek capital letter epsilon, U+0395"),
    ent!(918, "Zeta", "greek capital letter zeta, U+0396"),
    ent!(919, "Eta", "greek capital letter eta, U+0397"),
    ent!(920, "Theta", "greek capital letter theta, U+0398 ISOgrk3"),
    ent!(921, "Iota", "greek capital letter iota, U+0399"),
    ent!(922, "Kappa", "greek capital letter kappa, U+039A"),
    ent!(923, "Lambda", "greek capital letter lambda, U+039B ISOgrk3"),
    ent!(924, "Mu", "greek capital letter mu, U+039C"),
    ent!(925, "Nu", "greek capital letter nu, U+039D"),
    ent!(926, "Xi", "greek capital letter xi, U+039E ISOgrk3"),
    ent!(927, "Omicron", "greek capital letter omicron, U+039F"),
    ent!(928, "Pi", "greek capital letter pi, U+03A0 ISOgrk3"),
    ent!(929, "Rho", "greek capital letter rho, U+03A1"),
    ent!(931, "Sigma", "greek capital letter sigma, U+03A3 ISOgrk3"),
    ent!(932, "Tau", "greek capital letter tau, U+03A4"),
    ent!(
        933,
        "Upsilon",
        "greek capital letter upsilon, U+03A5 ISOgrk3"
    ),
    ent!(934, "Phi", "greek capital letter phi, U+03A6 ISOgrk3"),
    ent!(935, "Chi", "greek capital letter chi, U+03A7"),
    ent!(936, "Psi", "greek capital letter psi, U+03A8 ISOgrk3"),
    ent!(937, "Omega", "greek capital letter omega, U+03A9 ISOgrk3"),
    ent!(945, "alpha", "greek small letter alpha, U+03B1 ISOgrk3"),
    ent!(946, "beta", "greek small letter beta, U+03B2 ISOgrk3"),
    ent!(947, "gamma", "greek small letter gamma, U+03B3 ISOgrk3"),
    ent!(948, "delta", "greek small letter delta, U+03B4 ISOgrk3"),
    ent!(949, "epsilon", "greek small letter epsilon, U+03B5 ISOgrk3"),
    ent!(950, "zeta", "greek small letter zeta, U+03B6 ISOgrk3"),
    ent!(951, "eta", "greek small letter eta, U+03B7 ISOgrk3"),
    ent!(952, "theta", "greek small letter theta, U+03B8 ISOgrk3"),
    ent!(953, "iota", "greek small letter iota, U+03B9 ISOgrk3"),
    ent!(954, "kappa", "greek small letter kappa, U+03BA ISOgrk3"),
    ent!(955, "lambda", "greek small letter lambda, U+03BB ISOgrk3"),
    ent!(956, "mu", "greek small letter mu, U+03BC ISOgrk3"),
    ent!(957, "nu", "greek small letter nu, U+03BD ISOgrk3"),
    ent!(958, "xi", "greek small letter xi, U+03BE ISOgrk3"),
    ent!(959, "omicron", "greek small letter omicron, U+03BF NEW"),
    ent!(960, "pi", "greek small letter pi, U+03C0 ISOgrk3"),
    ent!(961, "rho", "greek small letter rho, U+03C1 ISOgrk3"),
    ent!(
        962,
        "sigmaf",
        "greek small letter final sigma, U+03C2 ISOgrk3"
    ),
    ent!(963, "sigma", "greek small letter sigma, U+03C3 ISOgrk3"),
    ent!(964, "tau", "greek small letter tau, U+03C4 ISOgrk3"),
    ent!(965, "upsilon", "greek small letter upsilon, U+03C5 ISOgrk3"),
    ent!(966, "phi", "greek small letter phi, U+03C6 ISOgrk3"),
    ent!(967, "chi", "greek small letter chi, U+03C7 ISOgrk3"),
    ent!(968, "psi", "greek small letter psi, U+03C8 ISOgrk3"),
    ent!(969, "omega", "greek small letter omega, U+03C9 ISOgrk3"),
    ent!(
        977,
        "thetasym",
        "greek small letter theta symbol, U+03D1 NEW"
    ),
    ent!(978, "upsih", "greek upsilon with hook symbol, U+03D2 NEW"),
    ent!(982, "piv", "greek pi symbol, U+03D6 ISOgrk3"),
    ent!(8194, "ensp", "en space, U+2002 ISOpub"),
    ent!(8195, "emsp", "em space, U+2003 ISOpub"),
    ent!(8201, "thinsp", "thin space, U+2009 ISOpub"),
    ent!(8204, "zwnj", "zero width non-joiner, U+200C NEW RFC 2070"),
    ent!(8205, "zwj", "zero width joiner, U+200D NEW RFC 2070"),
    ent!(8206, "lrm", "left-to-right mark, U+200E NEW RFC 2070"),
    ent!(8207, "rlm", "right-to-left mark, U+200F NEW RFC 2070"),
    ent!(8211, "ndash", "en dash, U+2013 ISOpub"),
    ent!(8212, "mdash", "em dash, U+2014 ISOpub"),
    ent!(8216, "lsquo", "left single quotation mark, U+2018 ISOnum"),
    ent!(8217, "rsquo", "right single quotation mark, U+2019 ISOnum"),
    ent!(8218, "sbquo", "single low-9 quotation mark, U+201A NEW"),
    ent!(8220, "ldquo", "left double quotation mark, U+201C ISOnum"),
    ent!(8221, "rdquo", "right double quotation mark, U+201D ISOnum"),
    ent!(8222, "bdquo", "double low-9 quotation mark, U+201E NEW"),
    ent!(8224, "dagger", "dagger, U+2020 ISOpub"),
    ent!(8225, "Dagger", "double dagger, U+2021 ISOpub"),
    ent!(8226, "bull", "bullet = black small circle, U+2022 ISOpub"),
    ent!(
        8230,
        "hellip",
        "horizontal ellipsis = three dot leader, U+2026 ISOpub"
    ),
    ent!(8240, "permil", "per mille sign, U+2030 ISOtech"),
    ent!(8242, "prime", "prime = minutes = feet, U+2032 ISOtech"),
    ent!(
        8243,
        "Prime",
        "double prime = seconds = inches, U+2033 ISOtech"
    ),
    ent!(
        8249,
        "lsaquo",
        "single left-pointing angle quotation mark, U+2039 ISO proposed"
    ),
    ent!(
        8250,
        "rsaquo",
        "single right-pointing angle quotation mark, U+203A ISO proposed"
    ),
    ent!(8254, "oline", "overline = spacing overscore, U+203E NEW"),
    ent!(8260, "frasl", "fraction slash, U+2044 NEW"),
    ent!(8364, "euro", "euro sign, U+20AC NEW"),
    ent!(
        8465,
        "image",
        "blackletter capital I = imaginary part, U+2111 ISOamso"
    ),
    ent!(
        8472,
        "weierp",
        "script capital P = power set = Weierstrass p, U+2118 ISOamso"
    ),
    ent!(
        8476,
        "real",
        "blackletter capital R = real part symbol, U+211C ISOamso"
    ),
    ent!(8482, "trade", "trade mark sign, U+2122 ISOnum"),
    ent!(
        8501,
        "alefsym",
        "alef symbol = first transfinite cardinal, U+2135 NEW"
    ),
    ent!(8592, "larr", "leftwards arrow, U+2190 ISOnum"),
    ent!(8593, "uarr", "upwards arrow, U+2191 ISOnum"),
    ent!(8594, "rarr", "rightwards arrow, U+2192 ISOnum"),
    ent!(8595, "darr", "downwards arrow, U+2193 ISOnum"),
    ent!(8596, "harr", "left right arrow, U+2194 ISOamsa"),
    ent!(
        8629,
        "crarr",
        "downwards arrow with corner leftwards = carriage return, U+21B5 NEW"
    ),
    ent!(8656, "lArr", "leftwards double arrow, U+21D0 ISOtech"),
    ent!(8657, "uArr", "upwards double arrow, U+21D1 ISOamsa"),
    ent!(8658, "rArr", "rightwards double arrow, U+21D2 ISOtech"),
    ent!(8659, "dArr", "downwards double arrow, U+21D3 ISOamsa"),
    ent!(8660, "hArr", "left right double arrow, U+21D4 ISOamsa"),
    ent!(8704, "forall", "for all, U+2200 ISOtech"),
    ent!(8706, "part", "partial differential, U+2202 ISOtech"),
    ent!(8707, "exist", "there exists, U+2203 ISOtech"),
    ent!(
        8709,
        "empty",
        "empty set = null set = diameter, U+2205 ISOamso"
    ),
    ent!(8711, "nabla", "nabla = backward difference, U+2207 ISOtech"),
    ent!(8712, "isin", "element of, U+2208 ISOtech"),
    ent!(8713, "notin", "not an element of, U+2209 ISOtech"),
    ent!(8715, "ni", "contains as member, U+220B ISOtech"),
    ent!(8719, "prod", "n-ary product = product sign, U+220F ISOamsb"),
    ent!(8721, "sum", "n-ary summation, U+2211 ISOamsb"),
    ent!(8722, "minus", "minus sign, U+2212 ISOtech"),
    ent!(8727, "lowast", "asterisk operator, U+2217 ISOtech"),
    ent!(8730, "radic", "square root = radical sign, U+221A ISOtech"),
    ent!(8733, "prop", "proportional to, U+221D ISOtech"),
    ent!(8734, "infin", "infinity, U+221E ISOtech"),
    ent!(8736, "ang", "angle, U+2220 ISOamso"),
    ent!(8743, "and", "logical and = wedge, U+2227 ISOtech"),
    ent!(8744, "or", "logical or = vee, U+2228 ISOtech"),
    ent!(8745, "cap", "intersection = cap, U+2229 ISOtech"),
    ent!(8746, "cup", "union = cup, U+222A ISOtech"),
    ent!(8747, "int", "integral, U+222B ISOtech"),
    ent!(8756, "there4", "therefore, U+2234 ISOtech"),
    ent!(
        8764,
        "sim",
        "tilde operator = varies with = similar to, U+223C ISOtech"
    ),
    ent!(8773, "cong", "approximately equal to, U+2245 ISOtech"),
    ent!(
        8776,
        "asymp",
        "almost equal to = asymptotic to, U+2248 ISOamsr"
    ),
    ent!(8800, "ne", "not equal to, U+2260 ISOtech"),
    ent!(8801, "equiv", "identical to, U+2261 ISOtech"),
    ent!(8804, "le", "less-than or equal to, U+2264 ISOtech"),
    ent!(8805, "ge", "greater-than or equal to, U+2265 ISOtech"),
    ent!(8834, "sub", "subset of, U+2282 ISOtech"),
    ent!(8835, "sup", "superset of, U+2283 ISOtech"),
    ent!(8836, "nsub", "not a subset of, U+2284 ISOamsn"),
    ent!(8838, "sube", "subset of or equal to, U+2286 ISOtech"),
    ent!(8839, "supe", "superset of or equal to, U+2287 ISOtech"),
    ent!(8853, "oplus", "circled plus = direct sum, U+2295 ISOamsb"),
    ent!(
        8855,
        "otimes",
        "circled times = vector product, U+2297 ISOamsb"
    ),
    ent!(
        8869,
        "perp",
        "up tack = orthogonal to = perpendicular, U+22A5 ISOtech"
    ),
    ent!(8901, "sdot", "dot operator, U+22C5 ISOamsb"),
    ent!(8968, "lceil", "left ceiling = apl upstile, U+2308 ISOamsc"),
    ent!(8969, "rceil", "right ceiling, U+2309 ISOamsc"),
    ent!(8970, "lfloor", "left floor = apl downstile, U+230A ISOamsc"),
    ent!(8971, "rfloor", "right floor, U+230B ISOamsc"),
    ent!(
        9001,
        "lang",
        "left-pointing angle bracket = bra, U+2329 ISOtech"
    ),
    ent!(
        9002,
        "rang",
        "right-pointing angle bracket = ket, U+232A ISOtech"
    ),
    ent!(9674, "loz", "lozenge, U+25CA ISOpub"),
    ent!(9824, "spades", "black spade suit, U+2660 ISOpub"),
    ent!(9827, "clubs", "black club suit = shamrock, U+2663 ISOpub"),
    ent!(
        9829,
        "hearts",
        "black heart suit = valentine, U+2665 ISOpub"
    ),
    ent!(9830, "diams", "black diamond suit, U+2666 ISOpub"),
];

/// Lookup the given entity in the entities table.
///
/// Upstream scans linearly with `xmlStrEqual`; the same table is scanned
/// here.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// const htmlEntityDesc *htmlEntityLookup(const xmlChar *name);
/// ```
pub unsafe fn htmlEntityLookup(name: *const xmlChar) -> *const _htmlEntityDesc {
    crate::libxml2::c_heap(|| {
        if name.is_null() {
            return ptr::null();
        }
        let bytes = unsafe { xmlstr_to_bytes(name) };
        for e in HTML40_ENTITIES {
            let ename = unsafe { core::ffi::CStr::from_ptr(e.name) }.to_bytes();
            if bytes == ename {
                return e as *const _htmlEntityDesc;
            }
        }
        ptr::null()
    })
}


/// Lookup helper used by `htmlEncodeEntities` (avoids the extern entry point
/// in the hot path; identical semantics).
#[inline]
unsafe fn html_entity_value_lookup_static(value: c_uint) -> *const _htmlEntityDesc {
    for e in HTML40_ENTITIES {
        if e.value == value {
            return e as *const _htmlEntityDesc;
        }
    }
    ptr::null()
}

// ═══════════════════════════════════════════════════════════════════════════════
// Auto-close element rules (HTMLparser.c htmlStartClose / htmlScriptAttributes)
// ═══════════════════════════════════════════════════════════════════════════════

/// Start tags that imply the end of the current element (libxml2 2.9.14
/// HTMLparser.c `htmlStartClose`, the version PHP's C build runs on). Each
/// pair `(old, new)` means: starting element `new` implicitly closes `old`.
static HTML_START_CLOSE: &[(&str, &str)] = &[
    ("a", "a"),
    ("a", "fieldset"),
    ("a", "table"),
    ("a", "td"),
    ("a", "th"),
    ("address", "dd"),
    ("address", "dl"),
    ("address", "dt"),
    ("address", "form"),
    ("address", "li"),
    ("address", "ul"),
    ("b", "center"),
    ("b", "p"),
    ("b", "td"),
    ("b", "th"),
    ("big", "p"),
    ("caption", "col"),
    ("caption", "colgroup"),
    ("caption", "tbody"),
    ("caption", "tfoot"),
    ("caption", "thead"),
    ("caption", "tr"),
    ("col", "col"),
    ("col", "colgroup"),
    ("col", "tbody"),
    ("col", "tfoot"),
    ("col", "thead"),
    ("col", "tr"),
    ("colgroup", "colgroup"),
    ("colgroup", "tbody"),
    ("colgroup", "tfoot"),
    ("colgroup", "thead"),
    ("colgroup", "tr"),
    ("dd", "dt"),
    ("dir", "dd"),
    ("dir", "dl"),
    ("dir", "dt"),
    ("dir", "form"),
    ("dir", "ul"),
    ("dl", "form"),
    ("dl", "li"),
    ("dt", "dd"),
    ("dt", "dl"),
    ("font", "center"),
    ("font", "td"),
    ("font", "th"),
    ("form", "form"),
    ("h1", "fieldset"),
    ("h1", "form"),
    ("h1", "li"),
    ("h1", "p"),
    ("h1", "table"),
    ("h2", "fieldset"),
    ("h2", "form"),
    ("h2", "li"),
    ("h2", "p"),
    ("h2", "table"),
    ("h3", "fieldset"),
    ("h3", "form"),
    ("h3", "li"),
    ("h3", "p"),
    ("h3", "table"),
    ("h4", "fieldset"),
    ("h4", "form"),
    ("h4", "li"),
    ("h4", "p"),
    ("h4", "table"),
    ("h5", "fieldset"),
    ("h5", "form"),
    ("h5", "li"),
    ("h5", "p"),
    ("h5", "table"),
    ("h6", "fieldset"),
    ("h6", "form"),
    ("h6", "li"),
    ("h6", "p"),
    ("h6", "table"),
    ("head", "a"),
    ("head", "abbr"),
    ("head", "acronym"),
    ("head", "address"),
    ("head", "b"),
    ("head", "bdo"),
    ("head", "big"),
    ("head", "blockquote"),
    ("head", "body"),
    ("head", "br"),
    ("head", "center"),
    ("head", "cite"),
    ("head", "code"),
    ("head", "dd"),
    ("head", "dfn"),
    ("head", "dir"),
    ("head", "div"),
    ("head", "dl"),
    ("head", "dt"),
    ("head", "em"),
    ("head", "fieldset"),
    ("head", "font"),
    ("head", "form"),
    ("head", "frameset"),
    ("head", "h1"),
    ("head", "h2"),
    ("head", "h3"),
    ("head", "h4"),
    ("head", "h5"),
    ("head", "h6"),
    ("head", "hr"),
    ("head", "i"),
    ("head", "iframe"),
    ("head", "img"),
    ("head", "kbd"),
    ("head", "li"),
    ("head", "listing"),
    ("head", "map"),
    ("head", "menu"),
    ("head", "ol"),
    ("head", "p"),
    ("head", "pre"),
    ("head", "q"),
    ("head", "s"),
    ("head", "samp"),
    ("head", "small"),
    ("head", "span"),
    ("head", "strike"),
    ("head", "strong"),
    ("head", "sub"),
    ("head", "sup"),
    ("head", "table"),
    ("head", "tt"),
    ("head", "u"),
    ("head", "ul"),
    ("head", "var"),
    ("head", "xmp"),
    ("hr", "form"),
    ("i", "center"),
    ("i", "p"),
    ("i", "td"),
    ("i", "th"),
    ("legend", "fieldset"),
    ("li", "li"),
    ("link", "body"),
    ("link", "frameset"),
    ("listing", "dd"),
    ("listing", "dl"),
    ("listing", "dt"),
    ("listing", "fieldset"),
    ("listing", "form"),
    ("listing", "li"),
    ("listing", "table"),
    ("listing", "ul"),
    ("menu", "dd"),
    ("menu", "dl"),
    ("menu", "dt"),
    ("menu", "form"),
    ("menu", "ul"),
    ("ol", "form"),
    ("ol", "ul"),
    ("option", "optgroup"),
    ("option", "option"),
    ("p", "address"),
    ("p", "blockquote"),
    ("p", "body"),
    ("p", "caption"),
    ("p", "center"),
    ("p", "col"),
    ("p", "colgroup"),
    ("p", "dd"),
    ("p", "dir"),
    ("p", "div"),
    ("p", "dl"),
    ("p", "dt"),
    ("p", "fieldset"),
    ("p", "form"),
    ("p", "frameset"),
    ("p", "h1"),
    ("p", "h2"),
    ("p", "h3"),
    ("p", "h4"),
    ("p", "h5"),
    ("p", "h6"),
    ("p", "head"),
    ("p", "hr"),
    ("p", "li"),
    ("p", "listing"),
    ("p", "menu"),
    ("p", "ol"),
    ("p", "p"),
    ("p", "pre"),
    ("p", "table"),
    ("p", "tbody"),
    ("p", "td"),
    ("p", "tfoot"),
    ("p", "th"),
    ("p", "title"),
    ("p", "tr"),
    ("p", "ul"),
    ("p", "xmp"),
    ("pre", "dd"),
    ("pre", "dl"),
    ("pre", "dt"),
    ("pre", "fieldset"),
    ("pre", "form"),
    ("pre", "li"),
    ("pre", "table"),
    ("pre", "ul"),
    ("s", "p"),
    ("script", "noscript"),
    ("small", "p"),
    ("span", "td"),
    ("span", "th"),
    ("strike", "p"),
    ("style", "body"),
    ("style", "frameset"),
    ("tbody", "tbody"),
    ("tbody", "tfoot"),
    ("td", "tbody"),
    ("td", "td"),
    ("td", "tfoot"),
    ("td", "th"),
    ("td", "tr"),
    ("tfoot", "tbody"),
    ("th", "tbody"),
    ("th", "td"),
    ("th", "tfoot"),
    ("th", "th"),
    ("th", "tr"),
    ("thead", "tbody"),
    ("thead", "tfoot"),
    ("title", "body"),
    ("title", "frameset"),
    ("tr", "tbody"),
    ("tr", "tfoot"),
    ("tr", "tr"),
    ("tt", "p"),
    ("u", "p"),
    ("u", "td"),
    ("u", "th"),
    ("ul", "address"),
    ("ul", "form"),
    ("ul", "menu"),
    ("ul", "ol"),
    ("ul", "pre"),
    ("xmp", "dd"),
    ("xmp", "dl"),
    ("xmp", "dt"),
    ("xmp", "fieldset"),
    ("xmp", "form"),
    ("xmp", "li"),
    ("xmp", "table"),
    ("xmp", "ul"),
];


/// libxml2 2.9.14 `htmlCheckAutoClose`: whether a start tag `new` closes
/// an open `old`, by a binary search of `htmlStartClose` (sorted by `old`,
/// then `new`, as `strcmp` orders them).
pub(crate) fn html_start_closes(old: &[u8], new: &[u8]) -> bool {
    HTML_START_CLOSE
        .binary_search_by(|(o, n)| o.as_bytes().cmp(old).then_with(|| n.as_bytes().cmp(new)))
        .is_ok()
}





// ═══════════════════════════════════════════════════════════════════════════════
// Element-rule stubs (upstream 2.14+ deprecated content-model functions)
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// Encoding helpers
// ═══════════════════════════════════════════════════════════════════════════════



/// Determine if a given attribute is a boolean attribute (HTMLtree.c
/// `htmlIsBooleanAttr`): ported decision tree over the XSLT 1.0 16.2
/// minimized-form attributes.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int htmlIsBooleanAttr(const xmlChar *name);
/// ```
#[no_mangle]
pub unsafe extern "C" fn htmlIsBooleanAttr(name: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| {
        if name.is_null() {
            return 0;
        }
        let b = unsafe { xmlstr_to_bytes(name) };
        if b.is_empty() {
            return 0;
        }
        let mut i = 0usize;
        let mut suffix: Option<&'static [u8]> = None;
        match b[i].to_ascii_lowercase() {
            b'c' => {
                i += 1;
                match b.get(i).map(|&x| x.to_ascii_lowercase()) {
                    Some(b'h') => suffix = Some(b"ecked"),
                    Some(b'o') => suffix = Some(b"mpact"),
                    _ => {}
                }
            }
            b'd' => {
                i += 1;
                match b.get(i).map(|&x| x.to_ascii_lowercase()) {
                    Some(b'e') => {
                        i += 1;
                        match b.get(i).map(|&x| x.to_ascii_lowercase()) {
                            Some(b'c') => suffix = Some(b"lare"),
                            Some(b'f') => suffix = Some(b"er"),
                            _ => {}
                        }
                    }
                    Some(b'i') => suffix = Some(b"sabled"),
                    _ => {}
                }
            }
            b'i' => suffix = Some(b"smap"),
            b'm' => suffix = Some(b"ultiple"),
            b'n' => {
                i += 1;
                if b.get(i).map(|&x| x.to_ascii_lowercase()) == Some(b'o') {
                    i += 1;
                    match b.get(i).map(|&x| x.to_ascii_lowercase()) {
                        Some(b'h') => suffix = Some(b"ref"),
                        Some(b'r') => suffix = Some(b"esize"),
                        Some(b's') => suffix = Some(b"hade"),
                        Some(b'w') => suffix = Some(b"rap"),
                        _ => {}
                    }
                }
            }
            b'r' => suffix = Some(b"eadonly"),
            b's' => suffix = Some(b"elected"),
            _ => {}
        }
        let Some(suffix) = suffix else {
            return 0;
        };
        if b.len() == i + 1 + suffix.len() && b[i + 1..].eq_ignore_ascii_case(suffix) {
            1
        } else {
            0
        }
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// Global switches / initializers
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// Deprecated parser entry points (upstream stubs)
// ═══════════════════════════════════════════════════════════════════════════════



// ═══════════════════════════════════════════════════════════════════════════════
// HTML parser contexts
// ═══════════════════════════════════════════════════════════════════════════════

/// The engine state half of a host allocation: exported `htmlParserCtxt*`
/// values are a genuine `_xmlParserCtxt` at offset 0 (C-visible: `sax`,
/// `userData`, `myDoc`, `html`, `options`, `wellFormed`, `errNo` are real C
/// fields) followed by the HTML engine's own state, which C never sees.
type HtmlOpaqueCtxt = crate::libxml2::xml::html::HtmlParserCtxt;

/// Byte offset of the engine state inside a host allocation: the exported
/// `htmlParserCtxt` is a real `xmlParserCtxt` at offset 0, then the state.
const HTML_CTXT_STATE_OFFSET: usize = size_of::<_xmlParserCtxt>();

/// The engine-state pointer inside a host HTML parser context allocation.
///
/// # Safety
///
/// - `ctxt` must be non-NULL and point to a host allocation created by
///   `html_ctxt_alloc` (directly or through the exported creators).
const unsafe fn html_state(ctxt: *mut c_void) -> *mut HtmlOpaqueCtxt {
    (ctxt as *mut u8).add(HTML_CTXT_STATE_OFFSET) as *mut HtmlOpaqueCtxt
}

/// Allocate a zero-initialized host HTML parser context: a real C-visible
/// `xmlParserCtxt` at offset 0 (with `html = 1` and the exported
/// `htmlDefaultSAXHandler` as the default SAX handler, matching upstream
/// `htmlNewParserCtxt`) followed by the engine state. The whole block is
/// freed by `htmlFreeParserCtxt`.
unsafe fn html_ctxt_alloc() -> *mut c_void {
    let total = HTML_CTXT_STATE_OFFSET + size_of::<HtmlOpaqueCtxt>();
    let mem = xmlMallocZero(total) as *mut u8;
    if mem.is_null() {
        return ptr::null_mut();
    }
    // UPSTREAM-PARITY (HTMLparser.c htmlInitParserCtxt): every HTML parser
    // context owns a name dictionary, created eagerly at construction and
    // stored in the ABI-visible `ctxt->dict`. This is load-bearing for
    // consumers: lxml installs `_initSaxDocument` as `sax.startDocument`,
    // which adopts `ctxt->dict` as `doc->dict`. Its `_MultiTagMatcher` then
    // interns tag names in that dict and compares element name pointers by
    // address, so a NULL `ctxt->dict` makes `iter("html")` silently match
    // nothing. `dictNames` stays 0 for HTML (upstream never sets it), so a
    // bare-C `htmlReadMemory` still leaves `doc->dict` NULL, as upstream.
    let dict = crate::libxml2::abi::exports_xml2::xmlDictCreate();
    if dict.is_null() {
        // htmlNewSAXParserCtxt failure path: free the half-built context and
        // return NULL rather than letting a dict-less context escape.
        xmlFreeImpl(mem as *mut c_void);
        return ptr::null_mut();
    }
    let state = mem.add(HTML_CTXT_STATE_OFFSET) as *mut HtmlOpaqueCtxt;
    unsafe {
        ptr::write(state, HtmlOpaqueCtxt::new());
        (*state).host = mem as *mut _xmlParserCtxt;
        // C-visible context: HTML parser contexts are `html = 1` from
        // creation (upstream htmlNewSAXParserCtxt/htmlNewParserCtxt), and a
        // NULL sax selects the exported htmlDefaultSAXHandler global.
        let c = mem as *mut _xmlParserCtxt;
        (*c).html = 1;
        // Upstream htmlInitParserCtxt: a fresh context is well-formed and in
        // XML_PARSER_START (the HTML push driver transitions from there).
        (*c).wellFormed = 1;
        (*c).instate = crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_START as c_int;
        (*c).dict = dict;
        (*c).sax = ptr::addr_of!(crate::libxml2::abi::data_globals::htmlDefaultSAXHandler)
            as *const _xmlSAXHandler as *mut _xmlSAXHandler;
        // UPSTREAM-PARITY (HTMLparser.c htmlInitParserCtxt): with a NULL sax
        // the default HTML SAX handler is installed and `userData` is the
        // context itself; with a caller-provided sax, a NULL userData also
        // falls back to the context. Consumers (lxml's `_initSaxDocument`,
        // `_receiveParserError`) cast the callback argument straight back to
        // `xmlParserCtxt*`, so this must be the context pointer, not NULL.
        (*c).userData = mem as *mut c_void;
    }
    mem as *mut c_void
}

/// Store a copy of `buffer` (len bytes) as the context's engine input.
unsafe fn html_ctxt_set_input(ctxt: *mut c_void, buffer: *const c_char, size: c_int) {
    if buffer.is_null() || size <= 0 {
        return;
    }
    let st = unsafe { &mut *html_state(ctxt) };
    let slice = unsafe { core::slice::from_raw_parts(buffer as *const u8, size as usize) };
    st.input = slice.to_vec();
    st.has_input = true;
    st.input_pos = 0;
}

/// Whether the context's SAX handler has been replaced by a consumer, so a
/// whole-document HTML parse must *dispatch* callbacks (upstream always
/// dispatches; the candidate's direct tree builder is used only when the
/// default `xmlSAX2*` handler is installed, keeping the PHP court exact).
unsafe fn html_sax_is_custom(c: *mut _xmlParserCtxt) -> bool {
    if c.is_null() {
        return false;
    }
    let sax = unsafe { (*c).sax };
    if sax.is_null() {
        return false;
    }
    match unsafe { (*sax).startElement } {
        None => unsafe { (*sax).startElementNs.is_some() },
        Some(cb) => {
            cb as usize
                != crate::libxml2::abi::exports_xml2::xmlSAX2StartElement as *const () as usize
        }
    }
}




/// Create a parser context for an HTML in-memory document. The input buffer
/// must not contain any terminating null bytes.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// htmlParserCtxt *htmlCreateMemoryParserCtxt(const char *buffer, int size);
/// ```
#[no_mangle]
pub unsafe extern "C" fn htmlCreateMemoryParserCtxt(
    buffer: *const c_char,
    size: c_int,
) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        if buffer.is_null() || size <= 0 {
            return ptr::null_mut();
        }
        let host = unsafe { html_ctxt_alloc() };
        if host.is_null() {
            return ptr::null_mut();
        }
        unsafe { html_ctxt_set_input(host, buffer, size) };
        let st = unsafe { html_state(host) };
        if unsafe { !(*st).has_input || !html_ctxt_attach_input(host, ptr::null()) } {
            unsafe { crate::libxml2::xml::html::free_parser_ctxt(host) };
            return ptr::null_mut();
        }
        host
    })
}

/// Give an HTML context the `ctxt->input` that upstream's
/// `htmlCreateMemoryParserCtxt` and `htmlCreateFileParserCtxt` push: an
/// input named after the file, or an unnamed one for memory. Error handlers
/// read the position from it: php's `php_libxml_ctx_error_level` prints
/// "in <file>, line: N", or "in Entity, line: N" for an input without a name,
/// and only the bare message when the context has no input. The engine keeps
/// its own copy of the bytes, so the input carries none.
///
/// # Safety
///
/// - `host` must be a live HTML context from `html_ctxt_alloc` without an
///   input; `filename` is NULL or a C string.
unsafe fn html_ctxt_attach_input(host: *mut c_void, filename: *const c_char) -> bool {
    let c = host as *mut _xmlParserCtxt;
    let input = unsafe { crate::libxml2::abi::exports_parser::xmlNewInputStream(c) };
    if input.is_null() {
        return false;
    }
    unsafe {
        if !filename.is_null() {
            (*input).filename = c_strdup(filename);
        }
        (*c).input = input;
    }
    true
}

/// The empty-document case of `htmlParseDocument` (HTMLparser.c, libxml2
/// 2.9.14) for an input without a byte: the parser raises "Document is
/// empty" at 1:1, and the document SAX `startDocument` made keeps no
/// element: only the default HTML 4.0 DTD, unless `HTML_PARSE_NODEFDTD` is
/// set.
///
/// # Safety
///
/// - `ctxt` must be a live HTML context from `html_ctxt_alloc`.
unsafe fn html_parse_empty_document(ctxt: *mut c_void) -> c_int {
    let st = unsafe { html_state(ctxt) };
    let c = ctxt as *mut _xmlParserCtxt;
    unsafe {
        let (line, col): (c_int, c_int) = (1, 1);
        if !(*c).input.is_null() {
            (*(*c).input).line = line;
            (*(*c).input).col = col;
        }
        (*c).errNo = crate::libxml2::abi::types::XML_ERR_DOCUMENT_EMPTY;
        (*c).wellFormed = 0;
        (*c).nbErrors = (*c).nbErrors.wrapping_add(1);
        let delivery = crate::libxml2::xml::errors::parser_delivery(c);
        crate::libxml2::xml::errors::raise_error_streamed(
            ctxt,
            crate::libxml2::abi::types::XML_FROM_HTML,
            crate::libxml2::abi::types::XML_ERR_DOCUMENT_EMPTY,
            crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_ERROR as c_int,
            ptr::null(),
            line,
            col,
            ptr::null(),
            ptr::null(),
            ptr::null(),
            0,
            c"Document is empty\n".as_ptr(),
            None,
            None,
            delivery,
            None,
        );
        let doc = htmlNewDocNoDtD(ptr::null(), ptr::null());
        if doc.is_null() {
            return -1;
        }
        // xmlSAX2StartDocument: an HTML parser's document has XML_DOC_HTML only.
        (*doc).properties = crate::libxml2::abi::types::xmlDocProperties::XML_DOC_HTML as c_int;
        if (*st).options & HTML_PARSE_NODEFDTD == 0 {
            crate::libxml2::xml::dtd::create_int_subset(
                doc,
                c"html".as_ptr().cast(),
                c"-//W3C//DTD HTML 4.0 Transitional//EN".as_ptr().cast(),
                c"http://www.w3.org/TR/REC-html40/loose.dtd".as_ptr().cast(),
            );
        }
        (*st).doc = doc;
        (*c).myDoc = doc;
    }
    -1
}


/// Create a parser context for an HTML file. The file is read through the
/// registered `xmlParserInputBufferCreateFilenameDefault` (php streams
/// loader) when one is installed, else via the built-in file read.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// htmlParserCtxt *htmlCreateFileParserCtxt(const char *filename,
///                                          const char *encoding);
/// ```
///
/// # Safety
///
/// - `filename`/`encoding` must be NULL or valid NUL-terminated C strings
///   live for the call.
#[no_mangle]
pub unsafe extern "C" fn htmlCreateFileParserCtxt(
    filename: *const c_char,
    encoding: *const c_char,
) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        unsafe {
            if filename.is_null() {
                return ptr::null_mut();
            }
            let host = html_ctxt_alloc();
            if host.is_null() {
                return ptr::null_mut();
            }
            // UPSTREAM-PARITY (HTMLparser.c htmlCreateFileParserCtxt, libxml2
            // 2.9.14): the file is opened by xmlLoadExternalEntity(filename,
            // NULL, ctxt), so a registered external entity loader (php's
            // libxml_set_external_entity_loader) is asked for the main
            // document too. The loader reports its own failures (the default
            // one raises the I/O warning through this context); a NULL input
            // frees the context and returns NULL.
            let input = crate::libxml2::abi::exports_parser::xmlLoadExternalEntity(
                filename,
                ptr::null(),
                host as *mut _xmlParserCtxt,
            );
            if input.is_null() {
                crate::libxml2::xml::html::free_parser_ctxt(host);
                return ptr::null_mut();
            }
            let bytes =
                crate::libxml2::abi::exports_parser::input_bytes_owned(input).unwrap_or_default();
            if !html_ctxt_attach_input(host, filename) {
                crate::libxml2::xml::html::free_parser_ctxt(host);
                return ptr::null_mut();
            }
            if !encoding.is_null() {
                let st = html_state(host);
                (*st).encoding = c_strdup(encoding);
            }
            // An empty file is a valid input: htmlParseDocument reports
            // "Document is empty" for it.
            if !bytes.is_empty() {
                html_ctxt_set_input(host, bytes.as_ptr() as *const c_char, bytes.len() as c_int);
                if !(*html_state(host)).has_input {
                    crate::libxml2::xml::html::free_parser_ctxt(host);
                    return ptr::null_mut();
                }
            }
            host
        }
    })
}


/// Applies the options to the parser context (upstream `htmlCtxtUseOptions`):
/// returns 0 when all options are known, else the set of unknown or
/// unimplemented options. The internal parser engine does not implement
/// option-driven behavior, so only the return value is observable.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int htmlCtxtUseOptions(htmlParserCtxt *ctxt, int options);
/// ```
#[no_mangle]
pub unsafe extern "C" fn htmlCtxtUseOptions(ctxt: *mut c_void, options: c_int) -> c_int {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return -1;
        }
        let c = ctxt as *mut _xmlParserCtxt;
        let st = unsafe { html_state(ctxt) };
        // Historic storage rule: some options can only be enabled.
        unsafe {
            (*c).options =
                ((*c).options & HTML_OPTIONS_KEEP_MASK) | (options & HTML_OPTIONS_ALL_MASK);
            (*st).options = (*c).options;
        }
        // Return the set of unknown/unimplemented options (XML_PARSE_NOENT is
        // accepted and ignored, matching upstream).
        options & !HTML_OPTIONS_ALL_MASK & !crate::libxml2::abi::types::XML_PARSE_NOENT
    })
}

/// Parse an HTML document from the context's stored input and invoke the
/// SAX handlers.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int htmlParseDocument(htmlParserCtxt *ctxt);
/// ```
#[no_mangle]
pub unsafe extern "C" fn htmlParseDocument(ctxt: *mut c_void) -> c_int {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return -1;
        }
        let st = unsafe { html_state(ctxt) };
        // Blanks alone go through the engine, which reports "Document is
        // empty" where they end; no bytes at all are handled here.
        let empty = unsafe { !(*st).has_input || (*st).input.is_empty() };
        if empty {
            // A context with neither bytes nor an input was never given a
            // document.
            if unsafe { !(*st).has_input && (*(ctxt as *mut _xmlParserCtxt)).input.is_null() } {
                return -1;
            }
            return unsafe { html_parse_empty_document(ctxt) };
        }
        // The hosted engine raises the parse errors on this context (its
        // SAX error handlers, line and column), as libxml2 2.9.14's
        // htmlParseDocument does, and clears `wellFormed` for each.
        let c = ctxt as *mut _xmlParserCtxt;
        let doc = unsafe {
            html::parse_memory_enc_hosted(
                c,
                (*st).input.as_ptr() as *const c_char,
                (*st).input.len() as c_int,
                (*st).encoding,
                (*st).options,
                html_sax_is_custom(c),
            )
        };
        unsafe {
            (*st).doc = doc;
            (*c).myDoc = doc;
        }
        if doc.is_null() || unsafe { (*c).wellFormed } == 0 {
            -1
        } else {
            0
        }
    })
}



// ═══════════════════════════════════════════════════════════════════════════════
// Convenience read APIs (htmlCtxtRead* / htmlRead* / htmlSAXParse*)
// ═══════════════════════════════════════════════════════════════════════════════

















// ═══════════════════════════════════════════════════════════════════════════════
// Document creation
// ═══════════════════════════════════════════════════════════════════════════════

/// Creates a new HTML document without a DTD node if `URI` and `publicId`
/// are NULL.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDoc *htmlNewDocNoDtD(const xmlChar *URI, const xmlChar *ExternalID);
/// ```
#[no_mangle]
pub unsafe extern "C" fn htmlNewDocNoDtD(
    URI: *const xmlChar,
    publicId: *const xmlChar,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        let doc = unsafe { html::new_doc_no_dtd(ptr::null()) };
        if doc.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            // UPSTREAM-PARITY (HTMLparser.c htmlNewDocNoDtD): standalone=1,
            // charset=UTF-8, properties = XML_DOC_HTML | XML_DOC_USERBUILT.
            (*doc).standalone = 1;
            (*doc).charset =
                crate::libxml2::abi::types::xmlCharEncoding::XML_CHAR_ENCODING_UTF8 as c_int;
            (*doc).properties = crate::libxml2::abi::types::xmlDocProperties::XML_DOC_HTML as c_int
                | crate::libxml2::abi::types::xmlDocProperties::XML_DOC_USERBUILT as c_int;
            if !publicId.is_null() || !URI.is_null() {
                let dtd = crate::libxml2::xml::dtd::create_int_subset(
                    doc,
                    b"html\0" as *const u8 as *const xmlChar,
                    publicId,
                    URI,
                );
                if dtd.is_null() {
                    tree::free_doc(doc);
                    return ptr::null_mut();
                }
            }
        }
        doc
    })
}

/// Creates a new HTML document.
///
/// The document comes from the internal module's `html::new_doc` (the
/// crate's oracle-verified HTML module auto-creates the implicit
/// html/head/body skeleton, matching the crate's `htmlNewDoc` semantics);
/// the internal subset is attached exactly like upstream — the default HTML
/// 4.0 Transitional DTD when neither URI nor publicId is given, otherwise a
/// DTD with the supplied identifiers.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDoc *htmlNewDoc(const xmlChar *URI, const xmlChar *ExternalID);
/// ```
#[no_mangle]
pub unsafe extern "C" fn htmlNewDoc(
    URI: *const xmlChar,
    ExternalID: *const xmlChar,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        let doc = unsafe { html::new_doc(ptr::null()) };
        if doc.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            // UPSTREAM-PARITY (HTMLparser.c htmlNewDocNoDtD): standalone=1,
            // charset=UTF-8, properties = XML_DOC_HTML | XML_DOC_USERBUILT.
            (*doc).standalone = 1;
            (*doc).charset =
                crate::libxml2::abi::types::xmlCharEncoding::XML_CHAR_ENCODING_UTF8 as c_int;
            (*doc).properties = crate::libxml2::abi::types::xmlDocProperties::XML_DOC_HTML as c_int
                | crate::libxml2::abi::types::xmlDocProperties::XML_DOC_USERBUILT as c_int;
            if URI.is_null() && ExternalID.is_null() {
                let dtd = crate::libxml2::xml::dtd::create_int_subset(
                    doc,
                    b"html\0" as *const u8 as *const xmlChar,
                    b"-//W3C//DTD HTML 4.0 Transitional//EN\0" as *const u8 as *const xmlChar,
                    b"http://www.w3.org/TR/REC-html40/loose.dtd\0" as *const u8 as *const xmlChar,
                );
                if dtd.is_null() {
                    tree::free_doc(doc);
                    return ptr::null_mut();
                }
            } else if !ExternalID.is_null() || !URI.is_null() {
                let dtd = crate::libxml2::xml::dtd::create_int_subset(
                    doc,
                    b"html\0" as *const u8 as *const xmlChar,
                    ExternalID,
                    URI,
                );
                if dtd.is_null() {
                    tree::free_doc(doc);
                    return ptr::null_mut();
                }
            }
        }
        doc
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// Meta encoding (HTMLtree.c)
// ═══════════════════════════════════════════════════════════════════════════════





/// Look up an encoding declaration in the meta tags of the document.
///
/// The returned string points into attribute content (may contain trailing
/// garbage); it should be copied before modifying or freeing nodes —
/// upstream contract.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// const xmlChar *htmlGetMetaEncoding(xmlDoc *doc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn htmlGetMetaEncoding(doc: *mut _xmlDoc) -> *const xmlChar {
    // libxml2 2.9.14's htmlGetMetaEncoding, through the crate's port.
    crate::libxml2::c_heap(|| unsafe { crate::libxml2::abi::port_bridge::meta_encoding(doc) })
}

/// Creates or updates a meta tag with an encoding declaration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int htmlSetMetaEncoding(xmlDoc *doc, const xmlChar *encoding);
/// ```
///
/// The libxml2 2.9.14 algorithm (HTMLtree.c), which php 8.5 sees on the
/// system library: only a `<meta http-equiv="Content-Type" content=...>`
/// counts. Its content becomes `text/html; charset=<encoding>` unless it
/// already names the encoding; a NULL encoding removes it. Without one, a
/// new `<meta http-equiv="Content-Type">` is inserted as the first child of
/// `<head>`; a document without `<head>` is left alone (-1). The name "html"
/// is libxml2's entity pseudo-encoding and changes nothing.
///
/// # Safety
///
/// - `doc` is NULL or a valid document; `encoding` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn htmlSetMetaEncoding(doc: *mut _xmlDoc, encoding: *const xmlChar) -> c_int {
    use crate::libxml2::abi::exports_string::xmlStrcasestr;
    use crate::libxml2::abi::exports_tree::{xmlAddPrevSibling, xmlNewDocNode, xmlNewProp};
    use crate::libxml2::abi::exports_xml2::{
        xmlAddChild, xmlFreeNode, xmlSetProp, xmlStrcasecmp, xmlUnlinkNode,
    };
    /// Case-insensitive name test on an element node.
    unsafe fn named(node: *mut _xmlNode, name: &core::ffi::CStr) -> bool {
        unsafe { xmlStrcasecmp((*node).name, name.as_ptr().cast()) == 0 }
    }
    crate::libxml2::c_heap(|| unsafe {
        if doc.is_null() {
            return -1;
        }
        if xmlStrcasecmp(encoding, c"html".as_ptr().cast()) == 0 {
            return -1;
        }
        let mut newcontent: Vec<u8> = Vec::new();
        if !encoding.is_null() {
            newcontent.extend_from_slice(b"text/html; charset=");
            newcontent.extend_from_slice(xmlstr_to_bytes(encoding));
            // snprintf into char newcontent[100].
            newcontent.truncate(99);
        }
        newcontent.push(0);

        let is_elem =
            |n: *mut _xmlNode| (*n).type_ == XML_ELEMENT_NODE as c_int && !(*n).name.is_null();
        let mut head: *mut _xmlNode = ptr::null_mut();
        // Where the meta search starts: the children of <head>, or the
        // <meta> found on the way down (upstream's found_meta label).
        let mut cur = (*doc).children;
        let mut search: *mut _xmlNode = ptr::null_mut();
        let mut create_now = false;
        let mut at_head = false;
        let mut at_meta = false;
        // Search the html element.
        while !cur.is_null() {
            if is_elem(cur) {
                if named(cur, c"html") {
                    break;
                }
                if named(cur, c"head") {
                    at_head = true;
                    break;
                }
                if named(cur, c"meta") {
                    at_meta = true;
                    break;
                }
            }
            cur = (*cur).next;
        }
        if cur.is_null() {
            return -1;
        }
        if !at_head && !at_meta {
            // Search the head inside html.
            cur = (*cur).children;
            while !cur.is_null() {
                if is_elem(cur) {
                    if named(cur, c"head") {
                        break;
                    }
                    if named(cur, c"meta") {
                        head = (*cur).parent;
                        at_meta = true;
                        break;
                    }
                }
                cur = (*cur).next;
            }
            if cur.is_null() {
                return -1;
            }
            if !at_meta {
                at_head = true;
            }
        }
        if at_head {
            head = cur;
            if (*cur).children.is_null() {
                create_now = true;
            } else {
                search = (*cur).children;
            }
        } else {
            search = cur;
        }

        let mut meta: *mut _xmlNode = ptr::null_mut();
        let mut content: *const xmlChar = ptr::null();
        if !create_now {
            // Find the first meta carrying encoding information.
            cur = search;
            while !cur.is_null() {
                if is_elem(cur) && named(cur, c"meta") {
                    let mut attr = (*cur).properties;
                    let mut http = false;
                    content = ptr::null();
                    while !attr.is_null() {
                        let ch = (*attr).children;
                        if !ch.is_null()
                            && (*ch).type_ == XML_TEXT_NODE as c_int
                            && (*ch).next.is_null()
                        {
                            let value = (*ch).content as *const xmlChar;
                            if xmlStrcasecmp((*attr).name, c"http-equiv".as_ptr().cast()) == 0
                                && xmlStrcasecmp(value, c"Content-Type".as_ptr().cast()) == 0
                            {
                                http = true;
                            } else if !value.is_null()
                                && xmlStrcasecmp((*attr).name, c"content".as_ptr().cast()) == 0
                            {
                                content = value;
                            }
                            if http && !content.is_null() {
                                break;
                            }
                        }
                        attr = (*attr).next;
                    }
                    if http && !content.is_null() {
                        meta = cur;
                        break;
                    }
                }
                cur = (*cur).next;
            }
        }

        if meta.is_null() {
            if !encoding.is_null() && !head.is_null() {
                meta = xmlNewDocNode(doc, ptr::null_mut(), c"meta".as_ptr().cast(), ptr::null());
                if meta.is_null() {
                    return 0;
                }
                if (*head).children.is_null() {
                    xmlAddChild(head, meta);
                } else {
                    xmlAddPrevSibling((*head).children, meta);
                }
                xmlNewProp(
                    meta,
                    c"http-equiv".as_ptr().cast(),
                    c"Content-Type".as_ptr().cast(),
                );
                xmlNewProp(meta, c"content".as_ptr().cast(), newcontent.as_ptr());
            }
        } else if encoding.is_null() {
            // A NULL encoding removes the meta.
            xmlUnlinkNode(meta);
            xmlFreeNode(meta);
        } else if xmlStrcasestr(content, encoding).is_null() {
            // Change the document only for a real encoding change.
            xmlSetProp(meta, c"content".as_ptr().cast(), newcontent.as_ptr());
        }
        0
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// Serialization (HTMLtree.c)
// ═══════════════════════════════════════════════════════════════════════════════

/// Serialize `node` into a fresh `_xmlBuffer` via the internal HTML
/// serializer. Returns the buffer (caller frees with `io::buf_free`) or NULL.
unsafe fn html_serialize_to_buffer(node: *mut _xmlNode, format: c_int) -> *mut _xmlBuffer {
    let buf = io::buf_create(0);
    if buf.is_null() {
        return ptr::null_mut();
    }
    unsafe { html::serialize_node(node, buf, format) };
    buf
}

/// Whether an HTML save must serialize through the pseudo "HTML" output
/// encoding — upstream `htmlFindOutputEncoder` (HTMLtree.c) resolves the
/// encoding name for the convenience dumps, and a NULL name falls back to
/// "HTML". When "HTML" is in force the dumped UTF-8 is converted to ASCII
/// with HTML 4 named/numeric character references (`htmlUTF8ToHtml`,
/// HTMLparser.c). A declared non-NULL encoding gets a real output converter
/// upstream; the candidate has no output converters yet (Workstream 9 /
/// R-000157), so those names keep the raw UTF-8 pass-through.
///
/// # Safety
///
/// - `encoding` must be NULL or a valid NUL-terminated C string.
const unsafe fn html_pseudo_encoding_in_force(encoding: *const c_char) -> bool {
    if encoding.is_null() {
        return true;
    }
    let b = unsafe { std::ffi::CStr::from_ptr(encoding) }.to_bytes();
    b.eq_ignore_ascii_case(b"HTML")
}

/// Append the ASCII + HTML-entity form of a UTF-8 dump to `out` — upstream
/// `htmlUTF8ToHtml` byte semantics: ASCII passes through unchanged; a
/// multi-byte sequence is looked up in the HTML 4.0 value table and written
/// as `&name;`, or as a decimal reference `&#N;` when it has no name. An
/// incomplete sequence at the very end of the dump is dropped, exactly like
/// the upstream stream converter when it never receives another chunk.
///
/// # Safety
///
/// - `out` must be a valid writable `_xmlBuffer`; `content` must be readable
///   for `len` bytes.
unsafe fn html_buf_append_html_ascii(out: *mut _xmlBuffer, content: *const xmlChar, len: usize) {
    let mut i = 0usize;
    while i < len {
        let d = unsafe { *content.add(i) };
        if d < 0x80 {
            // Copy the whole ASCII run in one write.
            let start = i;
            i += 1;
            while i < len && unsafe { *content.add(i) } < 0x80 {
                i += 1;
            }
            io::buf_add(out, content.add(start), (i - start) as c_int);
            continue;
        }
        let (mut c, seqlen) = if d < 0xE0 {
            ((d & 0x1F) as c_uint, 2usize)
        } else if d < 0xF0 {
            ((d & 0x0F) as c_uint, 3usize)
        } else {
            ((d & 0x07) as c_uint, 4usize)
        };
        if len - i < seqlen {
            // Truncated trailing sequence: dropped, matching the stream
            // converter (no further chunk ever arrives).
            break;
        }
        for k in 1..seqlen {
            let dd = unsafe { *content.add(i + k) };
            c = (c << 6) | ((dd & 0x3F) as c_uint);
        }
        i += seqlen;
        let ent = unsafe { html_entity_value_lookup_static(c) };
        if ent.is_null() {
            // Decimal reference: htmlUTF8ToHtml's snprintf(nbuf, "#%u", c).
            io::buf_ccat(out, b'&');
            io::buf_ccat(out, b'#');
            let mut digits = [0u8; 10];
            let mut n = 0usize;
            let mut v = c;
            if v == 0 {
                digits[0] = b'0';
                n = 1;
            }
            while v > 0 {
                digits[n] = b'0' + (v % 10) as u8;
                n += 1;
                v /= 10;
            }
            while n > 0 {
                n -= 1;
                io::buf_ccat(out, digits[n]);
            }
            io::buf_ccat(out, b';');
        } else {
            io::buf_ccat(out, b'&');
            io::buf_cat(out, (*ent).name as *const xmlChar);
            io::buf_ccat(out, b';');
        }
    }
}

/// Return a buffer holding the final bytes of an HTML dump: when the pseudo
/// "HTML" output encoding is in force for `encoding`, a fresh buffer with the
/// ASCII + HTML-entity form of `buf`'s content (the original is freed);
/// otherwise `buf` itself. The caller frees the returned buffer in both
/// cases.
///
/// # Safety
///
/// - `buf` must be NULL or a valid `_xmlBuffer`; `encoding` must be NULL or a
///   valid NUL-terminated C string.
unsafe fn html_buf_apply_pseudo_encoding(
    buf: *mut _xmlBuffer,
    encoding: *const c_char,
) -> *mut _xmlBuffer {
    if buf.is_null() {
        return buf;
    }
    if !unsafe { html_pseudo_encoding_in_force(encoding) } {
        // A named encoding other than UTF-8 converts the dump through its
        // handler (libxml2 2.9.14 xmlFindCharEncodingHandler; characters it
        // cannot write become character references). Without a handler the
        // dump stays UTF-8.
        let name = unsafe { std::ffi::CStr::from_ptr(encoding) }.to_bytes();
        if crate::libxml2::xml::encoding::encoding_from_name(name)
            == xmlCharEncoding::XML_CHAR_ENCODING_UTF8
        {
            return buf;
        }
        let handler = crate::libxml2::xml::encoding::xmlFindCharEncodingHandler(encoding);
        if handler.is_null() {
            return buf;
        }
        let out = io::buf_create(0);
        if out.is_null() {
            return buf;
        }
        if crate::libxml2::xml::encoding::char_enc_out(handler, out, buf) < 0 {
            io::buf_free(out);
            return buf;
        }
        io::buf_free(buf);
        return out;
    }
    let len = io::buf_length(buf);
    if len <= 0 {
        return buf;
    }
    let content = io::buf_content(buf);
    let conv = io::buf_create(0);
    if conv.is_null() {
        return buf;
    }
    unsafe { html_buf_append_html_ascii(conv, content, len as usize) };
    io::buf_free(buf);
    conv
}

/// Serialize `node` into an `_xmlOutputBuffer` (writes the serialized bytes
/// through the output buffer's I/O channel).
unsafe fn html_serialize_to_obuf(obuf: *mut _xmlOutputBuffer, node: *mut _xmlNode, format: c_int) {
    if obuf.is_null() || node.is_null() {
        return;
    }
    let buf = unsafe { html_serialize_to_buffer(node, format) };
    if buf.is_null() {
        return;
    }
    let len = io::buf_length(buf);
    if len > 0 {
        let content = io::buf_content(buf);
        unsafe {
            io::output_buffer_write(obuf, len, content as *const c_char);
        }
    }
    io::buf_free(buf);
}





/// Serialize an HTML node to an output buffer with format.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void htmlNodeDumpFormatOutput(xmlOutputBuffer *buf, xmlDoc *doc, xmlNode *cur,
///                               const char *encoding, int format);
/// ```
#[no_mangle]
pub unsafe extern "C" fn htmlNodeDumpFormatOutput(
    buf: *mut _xmlOutputBuffer,
    _doc: *mut _xmlDoc,
    cur: *mut _xmlNode,
    _encoding: *const c_char,
    format: c_int,
) {
    crate::libxml2::c_heap(|| {
        unsafe { html_serialize_to_obuf(buf, cur, format) };
    })
}


/// Serialize an HTML document to an output buffer with format.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void htmlDocContentDumpFormatOutput(xmlOutputBuffer *buf, xmlDoc *cur,
///                                     const char *encoding, int format);
/// ```
#[no_mangle]
pub unsafe extern "C" fn htmlDocContentDumpFormatOutput(
    buf: *mut _xmlOutputBuffer,
    cur: *mut _xmlDoc,
    _encoding: *const c_char,
    format: c_int,
) {
    crate::libxml2::c_heap(|| {
        unsafe { html_serialize_to_obuf(buf, cur as *mut _xmlNode, format) };
    })
}

/// Serialize an HTML document to memory, also returning the size of the
/// result. The caller frees `mem` with `xmlFree`. The output is UTF-8
/// (upstream converts to the document encoding).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void htmlDocDumpMemoryFormat(xmlDoc *cur, xmlChar **mem, int *size, int format);
/// ```
#[no_mangle]
pub unsafe extern "C" fn htmlDocDumpMemoryFormat(
    cur: *mut _xmlDoc,
    mem: *mut *mut xmlChar,
    size: *mut c_int,
    format: c_int,
) {
    crate::libxml2::c_heap(|| {
        if mem.is_null() || size.is_null() {
            return;
        }
        unsafe {
            *mem = ptr::null_mut();
            *size = 0;
        }
        if cur.is_null() {
            return;
        }
        let buf = unsafe { html_serialize_to_buffer(cur as *mut _xmlNode, format) };
        if buf.is_null() {
            return;
        }
        // UPSTREAM-PARITY (HTMLtree.c htmlDocDumpMemoryFormat): the output
        // encoding is htmlGetMetaEncoding's (the http-equiv Content-Type meta
        // of the head), not doc->encoding. Without one the pseudo "HTML"
        // handler (htmlUTF8ToHtml) re-emits every non-ASCII character as an
        // HTML 4 named entity (&nbsp;, &eacute;) or a decimal reference: the
        // `&nbsp;` of DOMDocument::saveHTML() (ext/dom dom005).
        let meta = unsafe { crate::libxml2::abi::port_bridge::meta_encoding(cur) };
        let buf = unsafe { html_buf_apply_pseudo_encoding(buf, meta as *const c_char) };
        if buf.is_null() {
            return;
        }
        let len = io::buf_length(buf);
        if len > 0 {
            let content = io::buf_content(buf);
            unsafe {
                *mem = xml_strndup(content, len as usize);
                if !(*mem).is_null() {
                    *size = len;
                }
            }
        }
        io::buf_free(buf);
    })
}



/// Serialize an HTML document to a file using a given encoding and format.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int htmlSaveFileFormat(const char *filename, xmlDoc *cur,
///                        const char *encoding, int format);
/// ```
#[no_mangle]
pub unsafe extern "C" fn htmlSaveFileFormat(
    filename: *const c_char,
    cur: *mut _xmlDoc,
    encoding: *const c_char,
    format: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if cur.is_null() || filename.is_null() {
            return -1;
        }
        // UPSTREAM-PARITY (HTMLtree.c htmlSaveFileFormat, libxml2 2.9.14): the
        // document's <meta> charset is set to the encoding, or to UTF-8 when
        // none is given, before it is written, and the document keeps it
        // (DOMDocument::saveHTMLFile on a meta-less document writes
        // `<meta http-equiv="Content-Type" content="text/html; charset=UTF-8">`).
        let meta = if encoding.is_null() {
            c"UTF-8".as_ptr()
        } else {
            encoding
        };
        unsafe { htmlSetMetaEncoding(cur, meta.cast()) };
        // The file open funnels through the registered default
        // create-filename callback when present (php streams).
        let obuf = io::output_buffer_create_filename_routed(filename, ptr::null_mut(), 0);
        if obuf.is_null() {
            // UPSTREAM-PARITY: a failed output buffer yields 0, not -1.
            return 0;
        }
        // UPSTREAM-PARITY (HTMLtree.c htmlSaveFileFormat): the output buffer is
        // created with htmlFindOutputEncoder(caller-encoding) — NULL (php
        // saveHTMLFile passes htmlGetMetaEncoding, NULL for meta-less docs)
        // falls back to the pseudo "HTML" encoder (ASCII + HTML entities).
        let buf = unsafe { html_serialize_to_buffer(cur as *mut _xmlNode, format) };
        let buf = unsafe { html_buf_apply_pseudo_encoding(buf, encoding) };
        if buf.is_null() {
            io::output_buffer_close(obuf);
            return 0;
        }
        let len = io::buf_length(buf);
        if len > 0 {
            let content = io::buf_content(buf);
            unsafe {
                io::output_buffer_write(obuf, len, content as *const c_char);
            }
        }
        io::buf_free(buf);
        io::output_buffer_close(obuf)
    })
}





#[cfg(test)]
mod tests {
    use super::*;
    use crate::libxml2::xml::string::{xml_strdup, xml_strlen};

    /// Helper: run the pseudo-HTML transcode over `input` bytes and return
    /// the resulting ASCII string.
    fn transcode(input: &[u8]) -> String {
        let buf = io::buf_create(0);
        assert!(!buf.is_null());
        unsafe { html_buf_append_html_ascii(buf, input.as_ptr(), input.len()) };
        let content = io::buf_content(buf);
        let s = unsafe {
            let len = xml_strlen(content);
            String::from_utf8_lossy(core::slice::from_raw_parts(content, len)).to_string()
        };
        io::buf_free(buf);
        s
    }

    /// Phase 14.3 (dom S1 / html-save): the html convenience memory dump must
    /// serialize through the pseudo "HTML" output encoding when the document
    /// has no declared encoding — every non-ASCII character is re-emitted as
    /// an HTML 4 named entity (`&nbsp;`, `&eacute;`) or a decimal reference
    /// (upstream htmlFindOutputEncoder's "HTML" fallback + htmlUTF8ToHtml).
    #[test]
    fn test_pseudo_html_transcode_semantics() {
        unsafe {
            // ASCII passes through untouched (the serializer's own
            // &lt;/&amp;/&gt; escapes must never be double-escaped).
            assert_eq!(transcode(b"a&lt;b&amp;c&gt;d"), "a&lt;b&amp;c&gt;d");
            // nbsp (U+00A0) and eacute (U+00E9) map to named entities.
            assert_eq!(transcode("a\u{a0}b\u{e9}c".as_bytes()), "a&nbsp;b&eacute;c");
            // U+2603 (snowman) has no HTML 4 name: decimal reference.
            assert_eq!(transcode("\u{2603}".as_bytes()), "&#9731;");
            // A truncated trailing sequence is dropped (stream semantics).
            assert_eq!(transcode(b"x\xc2"), "x");
        }
    }

    /// End-to-end, with the values of libxml2 2.9.14 (`DOMDocument::loadHTML`
    /// then `saveHTML` under PHP 8.5): a meta-less document parses its UTF-8
    /// bytes as ISO-8859-1 and htmlDocDumpMemoryFormat writes them as HTML 4
    /// references through the "HTML" pseudo encoding. The output encoding is
    /// htmlGetMetaEncoding's, so setting doc->encoding changes nothing; an
    /// http-equiv meta naming UTF-8 keeps the UTF-8 bytes raw.
    #[test]
    fn test_html_doc_dump_memory_pseudo_encoding() {
        unsafe fn dump(doc: *mut _xmlDoc) -> Vec<u8> {
            let mut mem: *mut xmlChar = ptr::null_mut();
            let mut size: c_int = 0;
            unsafe {
                htmlDocDumpMemoryFormat(doc, &mut mem, &mut size, 0);
                assert!(!mem.is_null());
                let out = core::slice::from_raw_parts(mem as *const u8, size as usize).to_vec();
                xmlFreeImpl(mem as *mut c_void);
                out
            }
        }
        const DT: &[u8] = b"<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.0 Transitional//EN\" \"http://www.w3.org/TR/REC-html40/loose.dtd\">\n";
        unsafe {
            let html = b"<html><body><p>a&nbsp;b&#160;c\xc3\xa9d</p></body></html>";
            let doc = html::parse_memory(html.as_ptr() as *const c_char, html.len() as c_int);
            assert!(!doc.is_null());
            assert!((*doc).encoding.is_null());
            let want = [
                DT,
                b"<html><body><p>a&nbsp;b&nbsp;c&Atilde;&copy;d</p></body></html>\n",
            ]
            .concat();
            assert_eq!(dump(doc), want);
            (*doc).encoding = xml_strdup(b"UTF-8\0" as *const u8 as *const xmlChar);
            assert_eq!(dump(doc), want);
            tree::free_doc(doc);

            let html = b"<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\"></head><body><p>a&nbsp;b&#160;c\xc3\xa9d</p></body></html>";
            let doc = html::parse_memory(html.as_ptr() as *const c_char, html.len() as c_int);
            assert!(!doc.is_null());
            let want = [DT, html.as_slice(), b"\n"].concat();
            let want = String::from_utf8(want)
                .unwrap()
                .replace("a&nbsp;b&#160;", "a\u{a0}b\u{a0}");
            assert_eq!(String::from_utf8_lossy(&dump(doc)), want);
            tree::free_doc(doc);
        }
    }

    thread_local! {
        /// The errors [`parse_errors_sink`] received: code, line, column and
        /// message.
        static PARSE_ERRORS: core::cell::RefCell<Vec<(c_int, c_int, c_int, String)>> =
            const { core::cell::RefCell::new(Vec::new()) };
    }

    /// A structured error handler recording each error in [`PARSE_ERRORS`],
    /// as `libxml_get_errors()` reports it.
    ///
    /// # Safety
    ///
    /// - `error` is NULL or a valid error record.
    unsafe extern "C" fn parse_errors_sink(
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
        PARSE_ERRORS.with(|l| l.borrow_mut().push((e.code, e.line, e.int2, msg)));
    }

    /// `DOMDocument::loadHTML($src, $options)` then `saveHTML()` with
    /// `formatOutput = $format`, as php 8.5 calls libxml2:
    /// htmlCreateMemoryParserCtxt, htmlCtxtUseOptions, htmlParseDocument and
    /// htmlDocDumpMemoryFormat. Returns the output and the errors.
    ///
    /// # Safety
    ///
    /// - Changes the thread's structured error handler while it runs.
    fn load_and_save_html(
        src: &[u8],
        options: c_int,
        format: c_int,
    ) -> (String, Vec<(c_int, c_int, c_int, String)>) {
        PARSE_ERRORS.with(|l| l.borrow_mut().clear());
        unsafe {
            crate::libxml2::abi::exports_xml2::xmlSetStructuredErrorFunc(
                ptr::null_mut(),
                Some(parse_errors_sink),
            );
            let ctxt = htmlCreateMemoryParserCtxt(src.as_ptr().cast(), src.len() as c_int);
            assert!(!ctxt.is_null());
            if options != 0 {
                htmlCtxtUseOptions(ctxt, options);
            }
            htmlParseDocument(ctxt);
            let doc = (*(ctxt as *mut _xmlParserCtxt)).myDoc;
            crate::libxml2::abi::exports_xml2::htmlFreeParserCtxt(ctxt);
            crate::libxml2::abi::exports_xml2::xmlSetStructuredErrorFunc(ptr::null_mut(), None);
            assert!(!doc.is_null());
            let mut mem: *mut xmlChar = ptr::null_mut();
            let mut size: c_int = 0;
            htmlDocDumpMemoryFormat(doc, &mut mem, &mut size, format);
            let out = String::from_utf8_lossy(core::slice::from_raw_parts(mem, size as usize))
                .into_owned();
            xmlFreeImpl(mem.cast());
            crate::libxml2::abi::exports_xml2::xmlFreeDoc(doc);
            (out, PARSE_ERRORS.with(|l| l.borrow().clone()))
        }
    }

    /// libxml2 2.9.14's htmlParseDocument (the implied html, head, body and
    /// p elements, auto-closing, misplaced tags and DOCTYPE) and
    /// htmlNodeDumpFormatOutput, against php8.5's output and errors for
    /// documents and for the fragments WordPress and Laravel load: no html
    /// or body, a meta charset head followed by text, text before the first
    /// block element, and LIBXML_HTML_NOIMPLIED | LIBXML_HTML_NODEFDTD ones.
    #[test]
    fn test_html_parse_document_as_2_9_14() {
        const D4: &str = "<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.0 Transitional//EN\" \"http://www.w3.org/TR/REC-html40/loose.dtd\">\n";
        const N: c_int = HTML_PARSE_NOIMPLIED | HTML_PARSE_NODEFDTD;
        type Case = (
            &'static str,
            c_int,
            c_int,
            String,
            &'static [(c_int, c_int, c_int, &'static str)],
        );
        let cases: &[Case] = &[
            (
                "hello",
                0,
                0,
                format!("{D4}<html><body><p>hello</p></body></html>\n"),
                &[],
            ),
            (
                "<b>x</b>",
                0,
                0,
                format!("{D4}<html><body><b>x</b></body></html>\n"),
                &[],
            ),
            (
                "<title>t</title>hello",
                0,
                0,
                format!("{D4}<html><head><title>t</title></head><body><p>hello</p></body></html>\n"),
                &[],
            ),
            (
                "a<p>b",
                0,
                0,
                format!("{D4}<html><body><p>a</p><p>b</p></body></html>\n"),
                &[],
            ),
            (
                "<html>t<body>u</body></html>",
                0,
                0,
                format!("{D4}<html><body><p>t</p>u</body></html>\n"),
                &[(800, 1, 13, "htmlParseStartTag: misplaced <body> tag\n")],
            ),
            (
                "<head><meta charset=\"utf-8\"></head>txt",
                0,
                0,
                format!("{D4}<html><head><meta charset=\"utf-8\"></head><body><p>txt</p></body></html>\n"),
                &[],
            ),
            (
                "<!-- c -->hi",
                0,
                0,
                format!("{D4}<!-- c --><html><body><p>hi</p></body></html>\n"),
                &[],
            ),
            (
                "<? x><!DOCTYPE html><p>x</p>",
                0,
                0,
                "<!DOCTYPE html>\n<html><body><p>x&gt;</p><p>x</p></body></html>\n".to_string(),
                &[(46, 1, 3, "PI is not started correctly"), (800, 1, 6, "Misplaced DOCTYPE declaration\n")],
            ),
            (
                "<table><tr><td>1</td></tr></table>t",
                0,
                0,
                format!("{D4}<html><body><table><tr><td>1</td></tr></table>t</body></html>\n"),
                &[],
            ),
            (
                " <div>x</div>",
                0,
                0,
                format!("{D4}<html><body><div>x</div></body></html>\n"),
                &[],
            ),
            (
                "<div class=\"wp-block\"><p>Hello <strong>World</strong></p><img src=\"a.jpg\" alt=\"\"></div>",
                N,
                0,
                "<div class=\"wp-block\"><p>Hello <strong>World</strong></p><img src=\"a.jpg\" alt=\"\"></div>\n".to_string(),
                &[],
            ),
            (
                "<?xml encoding=\"UTF-8\"><figure><img src=\"x.png\"><figcaption>c</figcaption></figure>",
                N,
                0,
                "<?xml encoding=\"UTF-8\"><figure><img src=\"x.png\"><figcaption>c</figcaption></figure>\n".to_string(),
                &[(801, 1, 31, "Tag figure invalid\n"), (801, 1, 60, "Tag figcaption invalid\n")],
            ),
            (
                "<meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\">Text <a href=\"/x?a=1&b=2\">link</a>",
                0,
                0,
                format!("{D4}<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\"></head><body><p>Text <a href=\"/x?a=1&amp;b=2\">link</a></p></body></html>\n"),
                &[(23, 1, 90, "htmlParseEntityRef: expecting ';'\n")],
            ),
            (
                "<head><meta charset=\"utf-8\"></head>Hello <b>x</b> world",
                0,
                0,
                format!("{D4}<html><head><meta charset=\"utf-8\"></head><body><p>Hello <b>x</b> world</p></body></html>\n"),
                &[],
            ),
            (
                "Intro text<p>para</p><ul><li>a<li>b</ul>",
                0,
                0,
                format!("{D4}<html><body><p>Intro text</p><p>para</p><ul><li>a</li><li>b</li></ul></body></html>\n"),
                &[],
            ),
            (
                "<p>One</p>\n<p>Two</p>",
                N,
                0,
                "<p>One<p>Two</p></p>\n".to_string(),
                &[],
            ),
            (
                "Plain text only",
                N,
                0,
                "<p>Plain text only</p>\n".to_string(),
                &[],
            ),
            (
                "<span>a</span> <span>b</span>",
                N,
                0,
                "<span>a<span>b</span></span>\n".to_string(),
                &[],
            ),
            (
                "<html><body><div id=\"app\"></div><script>window.x = 1 < 2 && 3;</script></body></html>",
                0,
                0,
                format!("{D4}<html><body><div id=\"app\"></div><script>window.x = 1 < 2 && 3;</script></body></html>\n"),
                &[],
            ),
            (
                "<?xml encoding=\"UTF-8\"><p>caf\u{e9}</p>",
                0,
                0,
                format!("{D4}<?xml encoding=\"UTF-8\"><html><body><p>caf&eacute;</p></body></html>\n"),
                &[],
            ),
            (
                "Text before <div>block</div> after",
                0,
                0,
                format!("{D4}<html><body><p>Text before </p><div>block</div> after</body></html>\n"),
                &[],
            ),
            (
                "<html><head><title>t</title></head><body><div><p>x</p><ul><li>a</li><li></li></ul><br></div></body></html>",
                0,
                1,
                format!("{D4}<html>\n<head><title>t</title></head>\n<body><div>\n<p>x</p>\n<ul>\n<li>a</li>\n<li>\n</ul>\n<br>\n</div></body>\n</html>\n"),
                &[],
            ),
            // A byte order mark is skipped, and counted in no column, only
            // when the input has the 4 bytes encoding detection reads.
            (
                "\u{feff}<p>a</b>x",
                0,
                0,
                format!("{D4}<html><body><p>ax</p></body></html>\n"),
                &[(76, 1, 9, "Unexpected end tag : b\n")],
            ),
            (
                "\u{feff}",
                0,
                0,
                format!("{D4}<html><body><p>&iuml;&raquo;&iquest;</p></body></html>\n"),
                &[],
            ),
            ("\u{feff} ", 0, 0, format!("{D4}\n"), &[(4, 1, 2, "Document is empty\n")]),
        ];
        for (i, (src, options, format, html, errors)) in cases.iter().enumerate() {
            // SAFETY: the handler is restored before the call returns.
            let (got, got_errors) =
                unsafe { load_and_save_html(src.as_bytes(), *options, *format) };
            assert_eq!(&got, html, "case {i}");
            let want: Vec<(c_int, c_int, c_int, String)> = errors
                .iter()
                .map(|(c, l, col, m)| (*c, *l, *col, (*m).to_string()))
                .collect();
            assert_eq!(got_errors, want, "case {i}");
        }
    }

    /// The tables htmlTagLookup and htmlCheckAutoClose search are sorted, as
    /// the binary searches over them need.
    #[test]
    fn test_html_tables_are_sorted() {
        let names: Vec<&[u8]> = HTML40_ELEMENTS
            .iter()
            // SAFETY: the table's names are static NUL-terminated strings.
            .map(|e| unsafe { core::ffi::CStr::from_ptr(e.name) }.to_bytes())
            .collect();
        assert_eq!(names.len(), 92);
        assert!(names.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(HTML_START_CLOSE.len(), 251);
        assert!(HTML_START_CLOSE.windows(2).all(
            |w| (w[0].0.as_bytes(), w[0].1.as_bytes()) < (w[1].0.as_bytes(), w[1].1.as_bytes())
        ));
        assert!(html_start_closes(b"p", b"div"));
        assert!(html_start_closes(b"ul", b"ol"));
        assert!(!html_start_closes(b"div", b"p"));
    }
}
