// Derived from libxml2 2.15.3 parser.c and SAX2.c, through libxml-rs 0.1.0-alpha.60 src/xml/parser/state.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XML parser state machine — document-level parsing with SAX dispatch (§85 Phase 3).
//!
//! This module implements the core parser state machine that orchestrates
//! tokenization and SAX event dispatch. It handles document structure:
//! prolog (XML declaration, DTD, misc), content (root element with children),
//! and epilog (misc after root). SAX events are dispatched through the
//! `SaxDispatcher` to the handlers registered in the parser context.
//!
//! # Upstream contract
//!
//! Mirrors upstream parser.c (SRC-LIBXML2-2.15.0-PARSER-C, oracle tree
//! `oracle/historical/src/libxml2-2.15.0/parser.c`). The parity target is the
//! system libxml2 2.15.3 oracle: diagnostics, tree structure, entity semantics
//! and exit codes must be byte-identical.
//!
//! # Conceptual behavior
//!
//! This module is the parser state machine that orchestrates tokenization and
//! SAX event dispatch: prolog (XML declaration, DTD, misc), content (root
//! element with children), epilog, entity reference expansion, recovery modes
//! and the push parser. It also implements the entity amplification guard
//! (`parser_entity_check`), entity content caching (`parse_entity_content`) and
//! attribute-value reference substitution (`substitute_refs`).
//!
//! # Ownership & safety invariants
//!
//! SAFETY: all raw `_xmlParserCtxt` / `_xmlEntity` / `_xmlNode` accesses are
//! audited unsafe blocks against the upstream ownership model: the context owns
//! its inputs and SAX handler; entity content parsed into `ent->children` is
//! owned by the entity declaration and freed with the DTD; the caller owns the
//! produced document (`xmlFreeDoc`). Borrowed pointers (node->parent,
//! node->doc, node->ns) are never freed here.
//!
//! # Historical quirks & epochs
//!
//! Epoch-pinned diagnostics: E-002 (single diagnostic since the 2.12.x error
//! rework, commit c6083a32), E-004 (entity content TEXT compact since 2.13.0,
//! commit 8d04f0ee), E-005 (exit 4 since 2.13.0; the entity-in-attribute fatal
//! error reported twice by the 2.13+ oracle, R-000121 hybrid). Security epochs:
//! default parser limits since 2.9.0 (QUIRK-0001, commit 52d8ade7), the
//! amplification guard since CVE-2014-3660 (SEC-0006, fixes be2a7eda and
//! 72a46a51), entity loop detection since CVE-2013-2877 (SEC-0004). 2.15.x:
//! xmlParseReference passes userData to SAX text callbacks (SEC-0011).
//!
//! # Deliberate oddities
//!
//! Deliberate oddities preserved for parity: the unconditional amplification
//! check with no XML_PARSE_HUGE bypass, disableSAX = 2 catastrophic stop with
//! 100-error suppression (xmlCtxtVErr parity), TEXT compact synthesis for
//! short text runs (R-000119), and the double report of XML_ERR_LT_IN_ATTRIBUTE
//! from the parser plus validation paths (R-000121, E-005 hybrid).
//!
//! # Proving courts
//!
//! PARSER court family; data-ABI probes ERROR-001 (48 malformed inputs x 4
//! passes, byte-identical) and TREE-001 (27-block structural fingerprint);
//! SECURITY-LIMITS amplification sweep; CLI-XMLLINT-0033/0034; and
//! `cargo test --lib` (counts generated into atlas/TEST_COUNTS.json by
//! tools/evidence/test_counts.py). Receipts under courts/receipts/phase-11.
//!
//! # Tempting simplifications that would break parity
//!
//! Removing the amplification guard would reintroduce CVE-2014-3660; parsing
//! entity content without the XML_ENT_EXPANDING guard would loop on recursive
//! declarations (CVE-2013-2877); not caching entity content in `ent->children`
//! would diverge from the debug dumps (R-000119); reporting errors at the
//! tokenizer current position instead of the exact detection point would shift
//! carets (R-000163). Never simplify the epoch hybrid — the single diagnostic
//! with exit 4 is the oracle current observable behavior.

use crate::libxml2::abi::callbacks::*;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlElementContentOccur::*;
use crate::libxml2::abi::types::xmlElementContentType::*;
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::abi::types::xmlElementTypeVal::*;
use crate::libxml2::abi::types::xmlEntityType::*;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::parser::input::{InputBuffer, InputStack};
use crate::libxml2::xml::parser::tokenizer::{XmlText, XmlToken, XmlTokenizer};
use crate::libxml2::xml::sax::dispatch::SaxDispatcher;
use core::ptr;
use std::os::raw::{c_char, c_int, c_uint, c_ulong, c_void};

// ─────────────────────────────────────────────────────────────────────────────
// Parser constants (parser states)
// ─────────────────────────────────────────────────────────────────────────────

// `ctxt->instate` is an ABI-visible field: consumers compiled against the
// real libxml2 headers (PHP ext/xml expat-compat `compat.c` gate on
// `instate == XML_PARSER_CONTENT` while resolving entity references) compare
// against the header's `xmlParserInputState` numbering. The single source of
// truth is `abi::types::xmlParserInputState` (which mirrors include/libxml/
// parser.h 2.15 verbatim); these aliases keep the write sites readable and
// make a future drift a compile-time error (SP-14.3.1-4, bug71592).
use crate::libxml2::abi::types::xmlParserInputState as ParserState;
const XML_PARSER_START: c_int = ParserState::XML_PARSER_START as c_int;
const XML_PARSER_MISC: c_int = ParserState::XML_PARSER_MISC as c_int;
const XML_PARSER_PROLOG: c_int = ParserState::XML_PARSER_PROLOG as c_int;
const XML_PARSER_CONTENT: c_int = ParserState::XML_PARSER_CONTENT as c_int;
const XML_PARSER_DTD: c_int = ParserState::XML_PARSER_DTD as c_int;
const XML_PARSER_EOF: c_int = ParserState::XML_PARSER_EOF as c_int;
const XML_PARSER_EPILOG: c_int = ParserState::XML_PARSER_EPILOG as c_int;
const XML_PARSER_XML_DECL: c_int = ParserState::XML_PARSER_XML_DECL as c_int;

/// XML_WAR_NS_URI (include/libxml/xmlerror.h:99) — a namespace URI that
/// fails xmlParseURISafe ("xmlns: ... is not a valid URI").
const XML_WAR_NS_URI: c_int = 99;

/// XML_WAR_NS_URI_RELATIVE (include/libxml/xmlerror.h:100) — the namespace
/// URI warning for relative (non-absolute) xmlns URIs.
const XML_WAR_NS_URI_RELATIVE: c_int = 100;

/// XML_NS_ERR_XML_NAMESPACE (include/libxml/xmlerror.h:200) — namespace
/// declaration errors (empty xmlns, xml-prefix misuse, xmlns redefinition).
const XML_NS_ERR_XML_NAMESPACE: c_int = 200;

/// XML_NS_ERR_UNDEFINED_NAMESPACE (include/libxml/xmlerror.h:201) — a
/// namespace prefix used on an element or attribute name has no binding in
/// scope. R-000166.
const XML_NS_ERR_UNDEFINED_NAMESPACE: c_int = 201;

/// XML_NS_ERR_QNAME (include/libxml/xmlerror.h:202) — a Name that is not a
/// well-formed QName (`a:b:c`, `:a`, `a:`, `p:1x`).
const XML_NS_ERR_QNAME: c_int = 202;

/// XML_NS_ERR_COLON (include/libxml/xmlerror.h:205) — a colon in an entity,
/// notation or PI name (2.9.14 parser.c xmlParseEntityDecl,
/// xmlParseNotationDecl, xmlParsePITarget).
pub(crate) const XML_NS_ERR_COLON: c_int = 205;

/// The Name at the start of `s` after its leading blanks, and the offset where
/// it ends: xmlParseName stops at the first byte that is neither an ASCII
/// NameChar nor part of a multi-byte character.
fn leading_decl_name(s: &[u8]) -> (&[u8], usize) {
    let start = s
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(s.len());
    let len = s[start..]
        .iter()
        .take_while(|&&b| {
            b >= 0x80 || b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'.' | b'-')
        })
        .count();
    (&s[start..start + len], start + len)
}

/// Where an entity declaration's name starts in `s`: after a parameter
/// entity's `%` when there is one (2.9.14 xmlParseEntityDecl).
fn entity_name_offset(s: &[u8]) -> usize {
    let lead = s
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(s.len());
    if s.get(lead) == Some(&b'%') {
        lead + 1
    } else {
        0
    }
}

/// Whether `b` may START an NCName (upstream `xmlIsNameStartChar` minus `:`).
/// Every non-ASCII byte starts a (multi-byte) Name character.
const fn ncname_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

/// Upstream `xmlParseQNameHashed`'s split rule applied to the raw Name the
/// tokenizer scanned.
///
/// Returns `(prefix, local, failed)`. `xmlParseQNameHashed` parses an NCName,
/// then — only when a `:` follows — a second NCName, and treats the result as
/// a QName only if what remains is NOT another `:`. Anything else (`a:b:c`,
/// `:a`, `a:`, `p:1x`) consumes the rest as an Nmtoken, keeps the WHOLE span as
/// the name, drops the prefix and reports XML_NS_ERR_QNAME. `name-colon.xml`
/// (`<a:b:c/>`) pins this: the oracle's element is `local=[a:b:c] prefix=`
/// after one code-202 error.
/// libxml2 2.9.14 `unsigned int xmlParserMaxDepth` (256): the element depth
/// past which, without `XML_PARSE_HUGE`, the parser stops.
pub(crate) fn parser_max_depth() -> c_uint {
    // SAFETY: a plain read of the exported global, which nothing in this
    // process writes concurrently with a parse.
    unsafe { crate::libxml2::abi::data_globals::xmlParserMaxDepth }.cast_unsigned()
}

/// libxml2 2.9.14's text for the depth limit (`nodePush` and
/// `xmlParseElementStart`), `%d` of `xmlParserMaxDepth`.
pub(crate) fn excessive_depth_msg() -> String {
    format!(
        "Excessive depth in document: {} use XML_PARSE_HUGE option\n",
        parser_max_depth().cast_signed()
    )
}

fn split_qname_bytes(name: &[u8]) -> (Option<Vec<u8>>, Vec<u8>, bool) {
    match name.iter().position(|&b| b == b':') {
        None => (None, name.to_vec(), false),
        Some(c) => {
            let prefix = &name[..c];
            let local = &name[c + 1..];
            let ok = !prefix.is_empty()
                && ncname_start(prefix[0])
                && !local.is_empty()
                && ncname_start(local[0])
                && !local.contains(&b':');
            if ok {
                (Some(prefix.to_vec()), local.to_vec(), false)
            } else {
                (None, name.to_vec(), true)
            }
        }
    }
}

/// Whether a namespace URI carries a scheme (`[a-zA-Z][a-zA-Z0-9+.-]*:`
/// prefix) — upstream xmlParseURISafe's `scheme == NULL` check.
const fn has_uri_scheme(uri: &[u8]) -> bool {
    let mut i = 0usize;
    if i < uri.len() && uri[i].is_ascii_alphabetic() {
        i += 1;
        while i < uri.len()
            && (uri[i].is_ascii_alphanumeric() || matches!(uri[i], b'+' | b'-' | b'.'))
        {
            i += 1;
        }
        return i < uri.len() && uri[i] == b':';
    }
    false
}

/// Whether a SAX `error` slot holds one of the candidate's legacy default
/// handlers (upstream error.c treats these as "do not invoke directly —
/// format via `xmlFormatError`" in `xmlVRaiseError`).
#[allow(dead_code)]
fn is_legacy_error_handler(cb: errorSAXFunc) -> bool {
    let ptr = cb as usize;
    ptr == crate::libxml2::xml::errors::XML_PARSER_ERROR_SAX1 as errorSAXFunc as usize
        || ptr
            == crate::libxml2::xml::sax::default::default_sax_handler::error as errorSAXFunc
                as usize
}

/// Whether a SAX `warning` slot holds the candidate's legacy default handler.
#[allow(dead_code)]
fn is_legacy_warning_handler(cb: warningSAXFunc) -> bool {
    let ptr = cb as usize;
    ptr == crate::libxml2::xml::errors::XML_PARSER_WARNING_SAX1 as errorSAXFunc as usize
        || ptr
            == crate::libxml2::xml::sax::default::default_sax_handler::warning as warningSAXFunc
                as usize
}

// ─────────────────────────────────────────────────────────────────────────────
// XmlParser
// ─────────────────────────────────────────────────────────────────────────────

/// The internal parser state machine.
///
/// Wraps a tokenizer and a C ABI parser context pointer. Provides methods for
/// parsing documents or chunks (push parser), dispatching SAX events, and
/// managing error state.
pub(crate) struct XmlParser {
    /// The tokenizer producing lexical tokens from the input stack.
    tokenizer: XmlTokenizer,
    /// Raw pointer to the C ABI `_xmlParserCtxt`.
    ctxt: *mut _xmlParserCtxt,
    /// Parser options bitmask (from `XML_PARSE_*` constants).
    options: c_int,
    /// Whether the handler uses SAX1 callbacks only.
    #[allow(dead_code)]
    sax1: bool,
    /// Incremental push-probe mode (helpers::parse_chunk). When set, SAX
    /// dispatch and error delivery are suppressed and an end-of-input inside
    /// an open construct pauses the parse silently instead of raising
    /// "Premature end of data" — the parse only reports success when the
    /// accumulated input forms a complete document (SP-14.3.1-3).
    probe: bool,
    /// The context was ALREADY not-well-formed when this parse began
    /// (`ctxt->wellFormed == 0` before the per-parse reset). PHP ext/xml's
    /// expat-compat layer zeroes `wellFormed` right after creating the push
    /// context and never re-arms it, so upstream parses run with
    /// wellFormed == 0 for the whole document: xmlParseReference then returns
    /// at its `if (!ctxt->wellFormed) return;` guard and the ENGINE never
    /// re-parses resolved entity content — the expat-compat `get_entity` side
    /// effects (h_cdata / h_default / external-entity-ref feeds) are the ONLY
    /// delivery. Re-substituting here would double the content
    /// (SP-14.3.1-4: bug30875/gh14834 regressions).
    started_unwellformed: bool,
    /// Set when a probe parse paused at an end-of-input that could continue.
    paused: bool,
    /// Suppress SAX delivery only (diagnostics still delivered). Used by the
    /// final xmlParseChunk pass after an early delivery: the completing parse
    /// already delivered every event, so the final pass must not rebuild the
    /// tree or re-invoke handlers, but trailing-epilog errors must surface.
    sax_suppressed: bool,
    /// The parse aborted on a construct truncated by the end of the
    /// currently available input (an unterminated start tag / CDATA). An
    /// incremental probe must NOT deliver in that case: a later push call may
    /// complete the construct, and delivering the partial events now could
    /// not be retracted (SP-14.3.1-3). Distinguishes "<a" (wait) from a
    /// complete-but-invalid document like "</foo>" closing "<foo:a>"
    /// (deliver; upstream parsed it eagerly — bug25666).
    truncated_abort: bool,
    /// Byte offset (into the accumulated input) where the construct that
    /// truncated the parse started — everything strictly before it was
    /// complete and deliverable (SP-14.3.1-6 eager semantics: upstream
    /// fires every event whose construct completed before the truncation
    /// point, even when the tail is mid-construct — test_events expects
    /// `start element` right after `<element ...>text</element` was fed
    /// with the end tag still unterminated).
    truncated_at: Option<usize>,
    /// Eager-partial delivery mode (SP-14.3.1-6): SAX and diagnostics stay ON
    /// (unlike the silent probe) but an end-of-input inside an open construct
    /// PAUSES the parse instead of raising "Premature end of data". Upstream
    /// parses each xmlParseChunk eagerly and fires every event whose construct
    /// completed, so a non-final call on an incomplete document delivers the
    /// events it can (XML_OPTION_PARSE_HUGE multi-call flow); the terminating
    /// call continues from where delivery stopped.
    partial_delivery: bool,
    /// Byte offset below which SAX events were already delivered by an earlier
    /// eager-partial parse of the same accumulated input. Re-parses (later
    /// non-final calls and the terminating call) suppress the events in
    /// [0, `sax_suppress_until`) and fire only the new tail, so nothing is
    /// delivered twice (SP-14.3.1-6). 0 = suppress nothing.
    sax_suppress_until: usize,
    /// SAX-mode namespace scope stack (prefix, href) of the currently open
    /// elements. Upstream keeps the in-scope namespace stack on the parser
    /// context (`ctxt->nsTab`/`nsNr`, pushed by `xmlParseStartTag2` and popped
    /// at element end), which is what makes an ancestor-declared prefix
    /// resolve for pure-SAX parses (no tree, `ctxt->node == NULL`). The
    /// candidate consults it when no tree is being built (PHP expat-compat
    /// SAX2 mode) and falls back to `xmlSearchNs` on the tree otherwise.
    ns_scope: Vec<(Vec<u8>, Vec<u8>)>,
    /// DTD attribute defaults by element name (upstream `ctxt->attsDefault`, a
    /// hash of `xmlDefAttrs` per (localname, prefix), filled while the
    /// internal subset's `ATTLIST` declarations are parsed). `xmlParseStartTag2`
    /// appends the defaults that are not already present on the tag to the
    /// SAX2 attribute set and reports their count as `nb_defaulted`
    /// (SP-14.3.1-4, bug35447: `type (literal|pattern|sub) "literal"`).
    dtd_attr_defaults: Vec<(Vec<u8>, Vec<(Vec<u8>, Vec<u8>)>)>,
    /// DTD-declared attribute TYPE by element name (upstream
    /// `ctxt->attsSpecial`/the DTD attribute descriptors):
    /// `(element_name, [(attr_name, xmlAttributeType)])`. The start-tag parse
    /// consults it to normalize declared attribute values (ID/IDREF(S)/
    /// ENTITY(IES)/NMTOKEN(S)/NOTATION/enumerations collapse whitespace —
    /// c14n-20 inC14N4's NMTOKENS `attr` and ID `id`).
    dtd_attr_types: Vec<(Vec<u8>, Vec<(Vec<u8>, c_int)>)>,
    /// Legacy-format "cur input" tail for the next raised parser error:
    /// upstream `xmlFormatError` prints the current (entity) input's
    /// `Entity: line N: ` info + window after the parent window
    /// (HOSTILE-FAILURE F2). Consumed by `raise_parser_error`.
    cur_error_tail: Option<(c_int, Option<(Vec<u8>, usize)>)>,
    /// Entity-amplification accumulation slot for references nested inside an
    /// entity-content sub-parse. Upstream's `xmlParserEntityCheck` takes the
    /// slot from `ctxt->input->entity->expandedSize`; the candidate records it
    /// here while [`Self::parse_entity_content_sax`] is running (NULL at the
    /// document level, where `ctxt->sizeentcopy` is the target).
    entity_slot: *mut c_ulong,
    /// Whether "Premature end of data in tag" was raised: libxml2 2.9.14's
    /// xmlParseElement reports it once, for the innermost open element,
    /// whatever errors came before.
    premature_end_reported: bool,
    /// A whole-document pull parse (`xmlParseDocument`), set by
    /// `helpers::parse_document`. libxml2 2.9.14's pull parser keeps
    /// reporting the end-of-document errors after earlier ones, while its push
    /// parser (xmlParseChunk: ext/xml, XMLReader) halts on a failed start tag
    /// and ends with its own checks, which the 2.12-style gates here still
    /// approximate.
    pull_document: bool,
    /// The base URI of the external DTD or parameter entity whose
    /// declarations are being processed: upstream's `ctxt->input->filename`
    /// while that entity is the current input (`Some(None)`: an input with no
    /// filename, so `ctxt->directory` is the base). `None` outside one.
    entity_base: Option<Option<Vec<u8>>>,
}

/// Per-element context handed from the (heavy) start-tag processing to the
/// slim `parse_element` wrapper, which drives the content loop and the close
/// sequence. Keeping these few values in a small struct — instead of the
/// start-tag locals staying live across the subtree parse — bounds the
/// per-nesting-level recursion stack (SP-14.3.1-7, bug65236 deep documents).
pub(crate) struct OpenElement {
    /// The element's (qualified) name, for end-tag matching, diagnostics,
    /// and the end-element SAX event.
    pub(crate) name: Vec<u8>,
    /// Line of the start tag, for mismatch / premature-end diagnostics.
    pub(crate) open_line: usize,
    /// Parser-scoped namespace-stack length before this element's own
    /// declarations were registered (restored at the close).
    pub(crate) ns_scope_mark: usize,
    /// Whether the start tag was self-closed / empty (`<a/>`): empty
    /// elements skip the content loop.
    pub(crate) empty: bool,
}

// ─── Construction and accessors ─────────────────────────────────────────────

// ═══════════════════════════════════════════════════════════════════════════════
// Token stream helpers
// ═══════════════════════════════════════════════════════════════════════════════

impl XmlParser {
    /// Create a new parser from an input stack and parser context.
    ///
    /// The tokenizer takes ownership of the input stack.
    ///
    /// # Safety
    ///
    /// `ctxt` must be a valid, properly initialized `_xmlParserCtxt`.
    pub unsafe fn new(input: InputStack, ctxt: *mut _xmlParserCtxt) -> Self {
        Self::new_with_mode(input, ctxt, false)
    }

    /// Create a new parser, optionally in incremental push-probe mode
    /// (`probe == true`, see the `probe` field docs).
    ///
    /// # Safety
    ///
    /// `ctxt` must be a valid, properly initialized `_xmlParserCtxt`.
    pub unsafe fn new_with_mode(input: InputStack, ctxt: *mut _xmlParserCtxt, probe: bool) -> Self {
        Self::new_with_flags(input, ctxt, probe, false)
    }

    /// Create a new parser with explicit probe / SAX-suppression flags.
    ///
    /// # Safety
    ///
    /// `ctxt` must be a valid, properly initialized `_xmlParserCtxt`.
    pub unsafe fn new_with_flags(
        input: InputStack,
        ctxt: *mut _xmlParserCtxt,
        probe: bool,
        sax_suppressed: bool,
    ) -> Self {
        let options = unsafe { (*ctxt).options };
        let initialized = unsafe { (*(*ctxt).sax).initialized };
        let sax1 = initialized != crate::libxml2::abi::types::XML_SAX2_MAGIC as u32;

        // Whether the consumer disabled well-formed tracking before this
        // parse (PHP expat-compat sets ctxt->wellFormed = 0 at create): read
        // BEFORE the per-parse state reset below.
        let started_unwellformed = unsafe { (*ctxt).wellFormed == 0 };

        // Set initial parser state
        unsafe {
            (*ctxt).instate = XML_PARSER_START;
            (*ctxt).wellFormed = 1;
            (*ctxt).errNo = XML_ERR_OK;
            (*ctxt).nbErrors = 0;
            (*ctxt).nbWarnings = 0;
        }

        let mut tokenizer = XmlTokenizer::new(input);
        // UPSTREAM-PARITY (parserInternals.h): without XML_PARSE_HUGE a name
        // longer than XML_MAX_NAME_LENGTH (50 000) is rejected; with it the
        // limit is XML_MAX_TEXT_LENGTH (10 000 000) (SP-14.3.1-6).
        tokenizer.set_max_name_length(
            if (options & crate::libxml2::abi::types::XML_PARSE_HUGE) != 0 {
                10_000_000
            } else {
                50_000
            },
        );
        // UPSTREAM-PARITY (parser.c xmlParseXMLDecl): XML_PARSE_OLD10 makes
        // any non-"1.0" declaration version fatal (the tokenizer records the
        // version diagnostic in scan order, so it needs the flag up front).
        tokenizer.set_old10((options & crate::libxml2::abi::types::XML_PARSE_OLD10) != 0);
        // The two SAX scanner entries word some diagnostics differently
        // (xmlParseStartTag2 vs xmlParseStartTag).
        tokenizer.set_sax2(!sax1);
        // Silent incremental probing (SP-14.3.1-3/-6): a completeness probe
        // must not raise EOF-truncation diagnostics for constructs that may
        // complete on a later push call (upstream xmlParseTryOrFinish only
        // scans a construct once its terminator is available in the current
        // buffer — xmlParseLookupGt/"-->"/"]">"/";" gates — so a non-final
        // call ending mid-construct keeps a clean context, errNo = 0,
        // wellFormed = 1; the error surfaces only on the terminating parse).
        tokenizer.set_silent_truncated(probe);

        XmlParser {
            tokenizer,
            ctxt,
            options,
            sax1,
            probe,
            started_unwellformed,
            paused: false,
            sax_suppressed,
            partial_delivery: false,
            sax_suppress_until: 0,
            truncated_abort: false,
            truncated_at: None,
            ns_scope: Vec::new(),
            dtd_attr_defaults: Vec::new(),
            dtd_attr_types: Vec::new(),
            cur_error_tail: None,
            entity_slot: ptr::null_mut(),
            premature_end_reported: false,
            pull_document: false,
            entity_base: None,
        }
    }

    /// Mark this parser as the whole-document pull parse (see
    /// `pull_document`).
    pub(crate) fn set_pull_document(&mut self) {
        self.pull_document = true;
    }

    /// Create an eager-partial delivery parser (SP-14.3.1-6): SAX and
    /// diagnostics stay on, an end-of-input inside an open construct pauses
    /// silently, and events whose position falls at or below
    /// `suppress_until` (already delivered by an earlier partial parse of the
    /// same accumulated input) are skipped. The tokenizer additionally splits
    /// character runs at `suppress_until`, so the event segmentation matches
    /// the earlier partial parse exactly and no text is lost or doubled
    /// across the delivery boundary. Used for NON-final calls: upstream parses
    /// each chunk eagerly, so an incomplete document still delivers every
    /// event whose construct completed.
    ///
    /// # Safety
    ///
    /// `ctxt` must be a valid, properly initialized `_xmlParserCtxt`;
    /// `suppress_until` must be a byte offset into the accumulated input
    /// (0 = suppress nothing).
    pub unsafe fn new_with_partial_resume(
        input: InputStack,
        ctxt: *mut _xmlParserCtxt,
        suppress_until: usize,
    ) -> Self {
        let mut parser = Self::new_with_resume(input, ctxt, suppress_until);
        parser.partial_delivery = true;
        // Eager-partial deliveries are non-final calls: constructs cut off by
        // the end of the currently available input must pause silently (they
        // may complete on a later push call), never raise (SP-14.3.1-6).
        parser.tokenizer.set_silent_truncated(true);
        parser
    }

    /// Create a resume parser (SP-14.3.1-6): like `new` but SAX events at or
    /// below `suppress_until` (already delivered by earlier eager-partial
    /// parses) are skipped and character runs split at the boundary. An
    /// end-of-input inside an open construct still raises (terminating-call
    /// semantics — upstream xmlParseChunk's terminate path reports
    /// "Premature end of data"; bug81351).
    ///
    /// # Safety
    ///
    /// `ctxt` must be a valid, properly initialized `_xmlParserCtxt`;
    /// `suppress_until` must be a byte offset into the accumulated input
    /// (0 = suppress nothing).
    pub unsafe fn new_with_resume(
        input: InputStack,
        ctxt: *mut _xmlParserCtxt,
        suppress_until: usize,
    ) -> Self {
        let mut parser = Self::new_with_flags(input, ctxt, false, false);
        parser.tokenizer.set_push_gt_wording(true);
        parser.sax_suppress_until = suppress_until;
        if suppress_until > 0 {
            parser.tokenizer.set_split_chars_at(Some(suppress_until));
        }
        parser
    }

    /// Return whether the parser dispatches through the SAX2 element
    /// callbacks (`startElementNs`/`endElementNs`) — upstream
    /// `xmlCtxtInitializeLate` (parser.c): SAX2 only when
    /// `XML_PARSE_SAX1` is not set, `sax->initialized == XML_SAX2_MAGIC` and
    /// SAX2 element handlers exist (or no SAX1 element handlers at all). PHP
    /// ext/xml's expat-compat layer resets `sax->initialized = 1` for
    /// `xml_parser_create()` (non-namespace) and keeps the magic for
    /// `xml_parser_create_ns()`; the two configurations must dispatch
    /// through SAX1 (raw QName + full attribute list, no namespace
    /// processing) and SAX2 respectively — bug50576/bug72714.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` whose
    ///   `sax` is a valid `_xmlSAXHandler`; only `initialized` and the
    ///   element-handler slots are read.
    pub(crate) fn sax2_mode(&self) -> bool {
        if (self.options & XML_PARSE_SAX1) != 0 {
            return false;
        }
        unsafe {
            let sax = &*(*self.ctxt).sax;
            if sax.initialized != crate::libxml2::abi::types::XML_SAX2_MAGIC as u32 {
                return false;
            }
            sax.startElementNs.is_some()
                || sax.endElementNs.is_some()
                || (sax.startElement.is_none() && sax.endElement.is_none())
        }
    }

    /// The `XML_ERR_NAME_REQUIRED` wording for a FAILED start-tag name parse:
    /// upstream `xmlParseStartTag` (the SAX1 scanner) says
    /// "xmlParseStartTag: invalid element name", `xmlParseStartTag2` says
    /// "StartTag: invalid element name".
    pub(crate) fn start_tag_invalid_name_msg(&self) -> &'static str {
        if self.sax2_mode() {
            "StartTag: invalid element name\n"
        } else {
            "xmlParseStartTag: invalid element name\n"
        }
    }

    /// Return whether the most recent probe parse paused at an
    /// end-of-input that could still continue (incomplete document).
    pub(crate) const fn is_paused(&self) -> bool {
        self.paused
    }

    /// Return whether the most recent parse aborted on a construct truncated
    /// by the end of the available input (see `truncated_abort`).
    pub(crate) const fn was_truncated_abort(&self) -> bool {
        self.truncated_abort
    }

    /// Byte offset where the truncating construct started (see
    /// `truncated_at`); `None` when the parse did not truncate.
    pub(crate) const fn truncated_offset(&self) -> Option<usize> {
        self.truncated_at
    }

    /// Mark the parse as aborted by a construct truncated by the end of the
    /// available input, remembering where the construct started so the caller
    /// can advance its eager-delivery boundary exactly to that point.
    fn set_truncated(&mut self) {
        self.truncated_abort = true;
        self.truncated_at = Some(self.tokenizer.last_token_start());
    }

    /// Get a mutable reference to the tokenizer.
    #[allow(dead_code)]
    pub const fn tokenizer(&mut self) -> &mut XmlTokenizer {
        &mut self.tokenizer
    }

    /// Get a shared reference to the parser context.
    ///
    /// # Safety
    ///
    /// The context pointer must remain valid.
    #[allow(dead_code)]
    pub unsafe fn ctxt(&self) -> &_xmlParserCtxt {
        unsafe { &*self.ctxt }
    }

    /// Get a mutable reference to the parser context.
    ///
    /// # Safety
    ///
    /// The context pointer must remain valid.
    #[allow(dead_code)]
    pub unsafe fn ctxt_mut(&mut self) -> &mut _xmlParserCtxt {
        unsafe { &mut *self.ctxt }
    }

    /// Get the raw parser context pointer.
    #[allow(dead_code)]
    pub const fn ctxt_raw(&self) -> *mut _xmlParserCtxt {
        self.ctxt
    }

    /// The input stack the tokenizer is reading through.
    ///
    /// Exposed so the persistent push driver ([`super::pushdrive`]) can drive
    /// the SAME lexical machinery the recursive parser uses, instead of
    /// growing a second XML grammar beside it.
    pub(crate) fn input_stack(&self) -> &InputStack {
        self.tokenizer.input()
    }

    /// Mutable access to the input stack (see [`Self::input_stack`]).
    pub(crate) fn input_stack_mut(&mut self) -> &mut InputStack {
        self.tokenizer.input_mut()
    }

    /// The BASE input buffer the tokenizer is reading (entity expansions push
    /// additional inputs above it). Used by the persistent driver to read the
    /// input's own authoritative accounting (`materialized_bytes` / `pos`).
    pub(crate) fn base_input(&self) -> &InputBuffer {
        self.input_stack().base_ref()
    }

    /// Mutable BASE input buffer (see [`Self::base_input`]).
    pub(crate) fn base_input_mut(&mut self) -> &mut InputBuffer {
        self.input_stack_mut().base_mut()
    }

    /// Return whether the parser is in recovery mode.
    const fn is_recovery(&self) -> bool {
        (self.options & XML_PARSE_RECOVER) != 0
    }

    /// Return whether pedantic mode (XML_PARSE_PEDANTIC) is active.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`
    ///   (established by `XmlParser::new`); only the `pedantic` field is
    ///   read.
    fn is_pedantic(&self) -> bool {
        unsafe { (*self.ctxt).pedantic != 0 }
    }

    /// Return whether SAX dispatch is currently disabled.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; only the
    ///   `disableSAX` field is read.
    fn is_sax_disabled(&self) -> bool {
        unsafe { (*self.ctxt).disableSAX != 0 }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Main parsing entry points
    // ─────────────────────────────────────────────────────────────────────────

    /// Parse a complete XML document.
    ///
    /// Returns 0 on success, -1 on error.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` (see
    ///   `XmlParser::new`); the function writes parser state fields
    ///   (`instate`, `standalone`, `wellFormed`, `disableSAX`, `errNo`) and
    ///   reads `myDoc`, which must be NULL or a valid `_xmlDoc` whose
    ///   `standalone` field is written.
    pub fn parse_document(&mut self) -> c_int {
        crate::libxml2::c_heap(|| {
            // Fire startDocument
            self.sax_start_document();

            // Update parser state
            unsafe {
                (*self.ctxt).instate = XML_PARSER_MISC;
            }

            // UPSTREAM-PARITY (parserInternals.c xmlParserGrow): an I/O source
            // whose read callback reported an error raises an XML_IO_UNKNOWN
            // warning at the first grow, then parsing continues onto the empty
            // content and reports "Document is empty" — both diagnostics appear
            // (HOSTILE-CALLBACKS C4).
            if self.tokenizer.input().current_ref().has_source_error() {
                // XML_IO_UNKNOWN = 1500 (include/libxml/xmlerror.h 2.15).
                const XML_IO_UNKNOWN: c_int = 1500;
                self.raise_error_now(
                    XML_FROM_IO,
                    XML_IO_UNKNOWN,
                    xmlErrorLevel::XML_ERR_WARNING as c_int,
                    "Unknown IO error\n".to_string(),
                    None,
                    None,
                    None,
                    0,
                );
                // fall through: the empty input then reports "Document is
                // empty" exactly like the oracle.
            }

            // UPSTREAM-PARITY (xmlParseDocument): an empty input is reported as
            // "Document is empty" before anything else. In an incremental probe
            // (or an eager-partial delivery) the empty input is simply "more data
            // expected" — it pauses without firing endDocument (SP-14.3.1-6).
            if self.tokenizer.is_input_empty() {
                if self.probe || self.partial_delivery {
                    self.paused = true;
                    return -2;
                }
                self.raise_error_now(
                    XML_FROM_PARSER,
                    XML_ERR_DOCUMENT_EMPTY,
                    xmlErrorLevel::XML_ERR_FATAL as c_int,
                    "Document is empty\n".to_string(),
                    None,
                    None,
                    None,
                    0,
                );
                self.sax_end_document();
                return -1;
            }

            // Parse prolog (XML declaration, DTD, misc). Returns whether a root
            // element start tag was seen (pushed back for parse_content); on
            // failure the relevant error ("Document is empty", "Start tag
            // expected", doc-level invalid element name) was already raised.
            let root_seen = match self.parse_prolog() {
                Ok(v) => v,
                Err(()) => {
                    if (self.probe || self.partial_delivery) && self.paused {
                        // End of the currently available input inside the prolog:
                        // the document may continue on a later push call. The
                        // document is not finished, so no endDocument fires
                        // (SP-14.3.1-6).
                        return -2;
                    }
                    if !self.is_recovery() {
                        self.sax_end_document();
                        return -1;
                    }
                    false
                }
            };

            if !root_seen {
                self.sax_end_document();
                return -1;
            }

            // Parse content (root element)
            unsafe {
                (*self.ctxt).instate = XML_PARSER_CONTENT;
            }
            if self.parse_content().is_err() && !self.is_recovery() {
                if (self.probe || self.partial_delivery) && self.paused {
                    // Same pause: the root element is not finished yet (no
                    // endDocument — SP-14.3.1-6).
                    return -2;
                }
                self.sax_end_document();
                return -1;
            }

            // UPSTREAM-PARITY: a catastrophic stop ends the parse here.
            if unsafe { (*self.ctxt).disableSAX } == 2 {
                self.sax_end_document();
                return -1;
            }

            // Parse epilog (misc after root). When the root parse already failed
            // (errNo set) it ends EARLY — upstream xmlParseDocument leaves the
            // trailing bytes unparsed and finishes the document, so no further
            // diagnostics may fire from the leftovers (R-000166 plus the
            // mismatch/start-tag continuation family: load_error2_gte2_12 must
            // not gain a spurious epilog warning for the content after the
            // stray </book> closed the root). Only an input fully consumed by
            // the root parse can have a meaningful epilog left.
            let epilog_failed = if self.tokenizer.input().current_ref().remaining().is_empty() {
                unsafe {
                    (*self.ctxt).instate = XML_PARSER_EPILOG;
                }
                self.parse_epilog().is_err()
            } else {
                false
            };
            if epilog_failed && !self.is_recovery() {
                self.sax_end_document();
                return -1;
            }

            // Mark EOF
            unsafe {
                (*self.ctxt).instate = XML_PARSER_EOF;
            }

            // UPSTREAM-PARITY: the parsed document inherits the standalone flag
            // from the XML declaration (tri-state: -1 unset, 0 "no", 1 "yes").
            unsafe {
                let doc = (*self.ctxt).myDoc;
                if !doc.is_null() {
                    (*doc).standalone = (*self.ctxt).standalone;
                }
            }

            self.sax_end_document();

            // UPSTREAM-PARITY (xmlParseDocument): a not-well-formed document is
            // a parse failure; the caller frees the partial tree.
            if unsafe { (*self.ctxt).wellFormed } == 0 {
                return -1;
            }
            0
        })
    }

    /// Parse a chunk of input (push parser mode).
    ///
    /// `chunk` contains the next bytes of input. If `terminate` is true,
    /// this is the final chunk and the document should be completed.
    ///
    /// Returns 0 on success, -1 on error.
    #[allow(dead_code)]
    pub fn parse_chunk(&mut self, chunk: &[u8], terminate: bool) -> c_int {
        crate::libxml2::c_heap(|| {
            // In push mode, we append data to the current input buffer
            // and continue parsing from where we left off.
            //
            // For now, we treat this as a simple feed: the tokenizer's input
            // is the concatenation of all chunks. A full implementation would
            // manage incremental parsing with proper state preservation.

            if chunk.is_empty() && !terminate {
                return 0;
            }

            // Push the chunk data as a new input on the stack
            let buf = InputBuffer::from_memory(chunk, None);
            self.tokenizer.push_input(buf);

            // If terminating, finish parsing the document
            if terminate {
                return self.parse_document();
            }

            0
        })
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Prolog parsing
    // ─────────────────────────────────────────────────────────────────────────

    /// Parse the prolog: XML declaration, DTD, and misc (comments, PIs,
    /// whitespace).
    ///
    /// Returns `Ok(true)` when the prolog ended at a root-element start tag
    /// (pushed back for `parse_content`), `Ok(false)` when it ended at EOF
    /// or non-'<' content (the caller raises "Start tag expected" —
    /// upstream `xmlParseDocument`), and `Err(())` on a fatal prolog error.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; the
    ///   `wellFormed` field is read to decide error reporting.
    fn parse_prolog(&mut self) -> Result<bool, ()> {
        loop {
            let (token, start) = self.tokenizer.next_token_with_start();
            // Document-level CDATA (and its tokenizer error) is reported as
            // "StartTag: invalid element name" — drop the recorded
            // CDATA-termination error first.
            if let XmlToken::Cdata { start_pos, .. } = &token {
                self.tokenizer.take_errors();
                let msg = self.start_tag_invalid_name_msg();
                self.raise_error_at(
                    XML_FROM_PARSER,
                    XML_ERR_NAME_REQUIRED,
                    xmlErrorLevel::XML_ERR_FATAL as c_int,
                    msg.to_string(),
                    None,
                    None,
                    None,
                    0,
                    *start_pos + 1,
                );
                return Err(());
            }
            // Document-level non-whitespace character data: upstream's MISC
            // state never scans char data — a non-'<' byte goes straight to
            // XML_PARSER_START_TAG, which raises XML_ERR_DOCUMENT_EMPTY
            // "Start tag expected, '<' not found". The tokenizer's character
            // scan would otherwise record XML_ERR_INVALID_CHAR ("PCDATA
            // invalid Char value 0" etc.) for an invalid byte in that run and
            // supersede the start-tag diagnostic (phase-16.7.8 push court:
            // `enc-utf32be-bom`, where upstream's missing UTF-32 BOM leaves
            // raw NUL bytes at the document start — the oracle reports code 4,
            // the candidate reported code 9). Drop those diagnostics first,
            // exactly like the CDATA arm above.
            if let XmlToken::Characters(text) = &token {
                if !self.text_is_whitespace_only(text) {
                    self.tokenizer.take_errors();
                }
            }
            self.raise_pending_errors();
            match token {
                XmlToken::Eof => {
                    // upstream "Start tag expected, '<' not found" (only
                    // while wellFormed). In an incremental probe (or an
                    // eager-partial delivery) the root element simply has not
                    // arrived yet — pause silently (SP-14.3.1-6).
                    if self.probe || self.partial_delivery {
                        self.paused = true;
                        return Err(());
                    }
                    if unsafe { (*self.ctxt).wellFormed } != 0 {
                        self.raise_error_now(
                            XML_FROM_PARSER,
                            XML_ERR_DOCUMENT_EMPTY,
                            xmlErrorLevel::XML_ERR_FATAL as c_int,
                            "Start tag expected, '<' not found\n".to_string(),
                            None,
                            None,
                            None,
                            0,
                        );
                    }
                    return Err(());
                }
                XmlToken::XmlDecl {
                    version,
                    encoding,
                    standalone,
                } => {
                    self.parse_xml_decl(version, encoding, standalone)?;
                    unsafe {
                        (*self.ctxt).instate = XML_PARSER_PROLOG;
                    }
                }
                XmlToken::DocType {
                    content,
                    unterminated,
                    start,
                } => {
                    // A DOCTYPE body cut off by the end of the available
                    // input (no closing `>` yet) may complete on a later push
                    // call: an incremental probe or eager-partial delivery
                    // must not parse the partial body (KEY-2). On a real
                    // terminating parse the partial body is parsed as-is
                    // (its errors surface through parse_dtd), matching the
                    // pre-KEY-2 behavior.
                    if unterminated && (self.probe || self.partial_delivery) {
                        self.set_truncated();
                        return Err(());
                    }
                    self.parse_dtd(&content, start)?;
                    unsafe {
                        (*self.ctxt).instate = XML_PARSER_PROLOG;
                    }
                    if self.push_loop_stops() {
                        return Err(());
                    }
                }
                // The two-phase DOCTYPE tokens exist only for the push driver
                // (`scan_doctype_decl` / `scan_doctype_subset`); the recursive
                // prolog always produces the whole-body `DocType` above.
                XmlToken::DocTypeDecl { .. } | XmlToken::DocTypeSubset { .. } => {
                    return Err(());
                }
                XmlToken::Comment { data, unterminated } => {
                    // UPSTREAM-PARITY (SP-14.3.1-8, gh20439_1): a comment cut
                    // off by the end of the available input (no `-->`) is a
                    // construct that may continue on a later push call — an
                    // incremental probe or eager-partial delivery must NOT
                    // fire the partial comment or deliver its
                    // "Comment not terminated" error; it pauses (truncated).
                    if unterminated && (self.probe || self.partial_delivery) {
                        self.set_truncated();
                        return Err(());
                    }
                    self.sax_comment(&data);
                }
                XmlToken::ProcessingInstruction {
                    target,
                    data,
                    unterminated,
                    ..
                } => {
                    // A PI cut off by the end of the available input (no
                    // `?>`) may complete on a later push call: an incremental
                    // probe or eager-partial delivery must NOT fire the
                    // partial PI or deliver its "never end" error; it pauses
                    // (KEY-3, mirroring unterminated comments/CDATA).
                    if unterminated && (self.probe || self.partial_delivery) {
                        self.set_truncated();
                        return Err(());
                    }
                    self.sax_pi(&target, &data);
                }
                XmlToken::Characters(text) => {
                    // Upstream misc stops at the first non-blank character;
                    // whitespace-only runs are skipped.
                    if !self.text_is_whitespace_only(&text) {
                        if unsafe { (*self.ctxt).wellFormed } != 0 {
                            self.raise_error_at(
                                XML_FROM_PARSER,
                                XML_ERR_DOCUMENT_EMPTY,
                                xmlErrorLevel::XML_ERR_FATAL as c_int,
                                "Start tag expected, '<' not found\n".to_string(),
                                None,
                                None,
                                None,
                                0,
                                start,
                            );
                        }
                        return Err(());
                    }
                }
                XmlToken::StartTag { .. } => {
                    // Start of root element — prolog is complete.
                    self.push_token_back(&token);
                    return Ok(true);
                }
                XmlToken::EndTag { start_pos, .. } => {
                    // UPSTREAM-PARITY: an end tag at document level fails the
                    // element-name parse (the SAX2/SAX1 start-tag wording
                    // applies) at the position right after '<'.
                    let msg = self.start_tag_invalid_name_msg();
                    self.raise_error_at(
                        XML_FROM_PARSER,
                        XML_ERR_NAME_REQUIRED,
                        xmlErrorLevel::XML_ERR_FATAL as c_int,
                        msg.to_string(),
                        None,
                        None,
                        None,
                        0,
                        start_pos + 1,
                    );
                    return Err(());
                }
                XmlToken::Reference(_) => {
                    // A reference at document level: upstream treats it as
                    // char data via xmlParseContent → "Start tag expected".
                    if unsafe { (*self.ctxt).wellFormed } != 0 {
                        self.raise_error_at(
                            XML_FROM_PARSER,
                            XML_ERR_DOCUMENT_EMPTY,
                            xmlErrorLevel::XML_ERR_FATAL as c_int,
                            "Start tag expected, '<' not found\n".to_string(),
                            None,
                            None,
                            None,
                            0,
                            start,
                        );
                    }
                    return Err(());
                }
                XmlToken::Cdata { .. } => {
                    // Handled above (document-level invalid element name).
                    unreachable!()
                }
            }
        }
    }

    /// Handle an XML declaration (`<?xml ...?>`).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; the
    ///   function writes `instate`, `version`, `encoding` and `standalone`.
    ///   The `version`/`encoding` pointers are heap buffers owned by the
    ///   context and released by `free_parser_ctxt` (upstream xmlFreeParserCtxt
    ///   frees ctxt->version/encoding/directory).
    pub(crate) fn parse_xml_decl(
        &mut self,
        version: Vec<u8>,
        encoding: Option<Vec<u8>>,
        standalone: Option<Vec<u8>>,
    ) -> Result<(), ()> {
        unsafe {
            (*self.ctxt).instate = XML_PARSER_XML_DECL;
        }

        // Store version
        if !version.is_empty() {
            let version_cstr = Self::vec_to_cstr(&version);
            unsafe {
                // A context is only reused after a full parse (ctxtReset),
                // so a stale version means a prior error path left one.
                if !(*self.ctxt).version.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(
                        (*self.ctxt).version as *mut c_void,
                    );
                }
                (*self.ctxt).version = version_cstr as *mut xmlChar;
            }
        }

        // Store encoding
        if let Some(enc) = encoding {
            let enc_cstr = Self::vec_to_cstr(&enc);
            unsafe {
                if !(*self.ctxt).encoding.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(
                        (*self.ctxt).encoding as *mut c_void,
                    );
                }
                (*self.ctxt).encoding = enc_cstr as *mut xmlChar;
                // UPSTREAM-PARITY (parser.c xmlParseXMLDecl / SAX2.c
                // xmlSAX2EndDocument): the declaration is only RECORDED on
                // the document at the end of the parse via xmlGetActualEncoding
                // — which resolves to the input encoder's name when one was
                // installed (a caller override). Under XML_PARSE_IGNORE_ENC the
                // declaration is ignored, so stamping it here would shadow the
                // caller-supplied encoding (PHP Dom\XMLDocument
                // overrideEncoding sets IGNORE_ENC and later fills
                // doc->encoding from its own argument when it is still NULL).
                let ignore_enc =
                    (*self.ctxt).options & crate::libxml2::abi::types::XML_PARSE_IGNORE_ENC != 0;
                if !ignore_enc && !(*self.ctxt).myDoc.is_null() {
                    let my_doc = (*self.ctxt).myDoc;
                    if (*my_doc).encoding.is_null() {
                        (*my_doc).encoding =
                            crate::libxml2::xml::string::xml_strdup((*self.ctxt).encoding);
                    }
                }
            }
        }

        // UPSTREAM-PARITY (parser.c xmlParseXMLDecl / xmlParseSDDecl): an
        // XML declaration without a standalone attribute yields -2; a
        // declared standalone="yes"/"no" yields 1/0.
        unsafe { (*self.ctxt).standalone = -2 };
        // Store standalone
        if let Some(sa) = standalone {
            if sa.eq_ignore_ascii_case(b"yes") {
                unsafe { (*self.ctxt).standalone = 1 };
            } else if sa.eq_ignore_ascii_case(b"no") {
                unsafe { (*self.ctxt).standalone = 0 };
            } else {
                self.set_warning("Invalid standalone value in XML declaration");
            }
        }

        Ok(())
    }

    /// Upstream `xmlParseTryOrFinish`'s `XML_PARSER_XML_DECL` non-declaration
    /// arm:
    ///
    /// ```c
    /// ctxt->version = xmlCharStrdup(XML_DEFAULT_VERSION);
    /// ```
    ///
    /// ONLY the version is set — no declaration parse and no `standalone`
    /// change (a document without a declaration keeps `-1`, not the `-2` a
    /// parsed declaration without a `standalone` pseudo-attribute leaves).
    pub(crate) fn set_default_version(&mut self) {
        unsafe {
            if (*self.ctxt).version.is_null() {
                (*self.ctxt).version = Self::vec_to_cstr(b"1.0");
            }
        }
    }

    /// Parse the DTD from a `<!DOCTYPE ...>` declaration.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` whose
    ///   `sax` pointer is a valid `_xmlSAXHandler` and whose `userData`
    ///   matches the SAX handler's expectations; `content` is a byte slice
    ///   owned by the caller and live for the call.
    fn parse_dtd(&mut self, content: &[u8], start: usize) -> Result<(), ()> {
        let (root_name, ext_id, sys_id, has_internal) = self.parse_doctype_decl(content)?;
        if has_internal {
            self.parse_internal_subset(content, Some(start))?;
        }
        self.finish_doctype(&root_name, ext_id.as_deref(), sys_id.as_deref())
    }

    /// The `<!DOCTYPE name (ExternalID)?` HEAD, mirroring upstream
    /// `xmlParseDocTypeDecl`: extract and record the root name and the external
    /// identifiers (on the CONTEXT, not via the SAX handler — that is what
    /// `externalSubset` and `xmlCtxtGetDocTypeDecl` read), then fire
    /// `internalSubset`. Returns `(root, ext, sys, has_internal)`.
    ///
    /// The push driver calls this and [`Self::parse_internal_subset`] in
    /// SEPARATE passes, because upstream sets `XML_PARSER_DTD` between them.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` whose `sax`
    ///   pointer is valid; `content` is a byte slice live for the call.
    pub(crate) fn parse_doctype_decl(
        &mut self,
        content: &[u8],
    ) -> Result<(Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>, bool), ()> {
        unsafe {
            (*self.ctxt).instate = XML_PARSER_DTD;
            (*self.ctxt).inSubset = 1;
        }

        // Extract the root element name (first word after DOCTYPE)
        let trimmed = content.trim_ascii_start();
        let root_name: Vec<u8> = trimmed
            .iter()
            .take_while(|&&b| {
                b.is_ascii_alphanumeric() || b == b'_' || b == b':' || b == b'-' || b == b'.'
            })
            .copied()
            .collect();

        // Check for external ID
        let after_root = &trimmed[root_name.len()..].trim_ascii_start();
        let (ext_id, sys_id) = Self::extract_external_id(after_root);

        // UPSTREAM-PARITY (parser.c xmlParseDocTypeDecl): a DOCTYPE whose
        // ExternalID is a SYSTEM or PUBLIC id marks ctxt->hasExternalSubset
        // — whether or not the external subset is ever loaded (a
        // non-validating processor is not obligated to load it). The flag
        // gates the fatal branch of xmlHandleUndeclaredEntity ([WFC: Entity
        // Declared]).
        if ext_id.is_some() || sys_id.is_some() {
            unsafe {
                (*self.ctxt).hasExternalSubset = 1;
            }
        }

        // `ctxt->intSubName = name; ctxt->extSubURI = URI; ctxt->extSubSystem =
        // publicId;` — the context owns the strings (extSubURI/extSubSystem are
        // released by xmlCtxtReset/free_parser_ctxt).
        unsafe {
            if !(*self.ctxt).intSubName.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl((*self.ctxt).intSubName as *mut c_void);
                (*self.ctxt).intSubName = ptr::null();
            }
            if !(*self.ctxt).extSubURI.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl((*self.ctxt).extSubURI as *mut c_void);
                (*self.ctxt).extSubURI = ptr::null_mut();
            }
            if !(*self.ctxt).extSubSystem.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(
                    (*self.ctxt).extSubSystem as *mut c_void,
                );
                (*self.ctxt).extSubSystem = ptr::null_mut();
            }
            if !root_name.is_empty() {
                (*self.ctxt).intSubName = Self::vec_to_cstr(&root_name);
            }
            if let Some(sys) = sys_id.as_ref() {
                (*self.ctxt).extSubURI = Self::vec_to_cstr(sys);
            }
            if let Some(ext) = ext_id.as_ref() {
                (*self.ctxt).extSubSystem = Self::vec_to_cstr(ext);
            }
        }

        // Check for internal subset (content between [...])
        let has_internal = content.contains(&b'[');

        // Fire internalSubset SAX event
        if !self.is_sax_disabled() && !self.below_delivery_boundary() {
            let name_cstr = if !root_name.is_empty() {
                Self::vec_to_cstr_null(root_name.as_slice())
            } else {
                ptr::null()
            };
            let ext_cstr = ext_id
                .as_ref()
                .map(|s| Self::vec_to_cstr_null(s.as_slice()))
                .unwrap_or(ptr::null());
            let sys_cstr = sys_id
                .as_ref()
                .map(|s| Self::vec_to_cstr_null(s.as_slice()))
                .unwrap_or(ptr::null());

            unsafe {
                let sax = &*(*self.ctxt).sax;
                let ctx = (*self.ctxt).userData;
                SaxDispatcher::internal_subset(sax, ctx, name_cstr, ext_cstr, sys_cstr);
                // internalSubset dispatch is synchronous; the three strings
                // are only valid for the callback (Phase 16 ASan fuzz fix).
                if !name_cstr.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
                }
                if !ext_cstr.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(ext_cstr as *mut c_void);
                }
                if !sys_cstr.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(sys_cstr as *mut c_void);
                }
            }
        }

        Ok((root_name, ext_id, sys_id, has_internal))
    }

    /// The DOCTYPE identifiers recorded by [`Self::parse_doctype_decl`], as
    /// owned copies — upstream `externalSubset` reads
    /// `ctxt->intSubName, ctxt->extSubSystem, ctxt->extSubURI` off the context,
    /// so the push driver needs them across the `XML_PARSER_DTD` boundary.
    pub(crate) fn doctype_decl_ids(&self) -> (Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>) {
        unsafe {
            let c = &*self.ctxt;
            let root = Self::cstr_to_vec(c.intSubName);
            let ext = Self::cstr_to_vec(c.extSubSystem as *const xmlChar);
            let sys = Self::cstr_to_vec(c.extSubURI as *const xmlChar);
            (
                root,
                if ext.is_empty() { None } else { Some(ext) },
                if sys.is_empty() { None } else { Some(sys) },
            )
        }
    }

    /// Copy a NUL-terminated `xmlChar` string into an owned `Vec`.
    fn cstr_to_vec(p: *const xmlChar) -> Vec<u8> {
        if p.is_null() {
            return Vec::new();
        }
        unsafe {
            let mut n = 0usize;
            while *p.add(n) != 0 {
                n += 1;
            }
            std::slice::from_raw_parts(p, n).to_vec()
        }
    }

    /// The `externalSubset` callback plus the external-subset LOAD, then
    /// `inSubset = 0` — upstream's tail of the MISC DOCTYPE arm and of
    /// `XML_PARSER_DTD`.
    pub(crate) fn finish_doctype(
        &mut self,
        root_name: &[u8],
        ext_id: Option<&[u8]>,
        sys_id: Option<&[u8]>,
    ) -> Result<(), ()> {
        // If there's an external ID (PUBLIC or SYSTEM) and the parser is in a
        // state that requires the external subset, parse it (upstream
        // xmlSAX2ExternalSubset: `ctxt->validate || (loadsubset & ~XML_SKIP_IDS)`
        // — DTDVALID, DTDLOAD and DTDATTR all trigger the load). A SYSTEM-only
        // DOCTYPE (no PUBLIC id) still references an external DTD.
        let want_ext = unsafe {
            let c = &*self.ctxt;
            c.validate != 0 || (c.loadsubset & !crate::libxml2::abi::constants::XML_SKIP_IDS) != 0
        };
        if (ext_id.is_some() || sys_id.is_some()) && want_ext {
            self.parse_external_subset(root_name, ext_id, sys_id)?;
        } else {
            // upstream still reports the external subset through the SAX
            // callback (the default handler may load it): mirror the callback
            // itself, with the context's recorded identifiers.
            self.fire_external_subset(root_name, ext_id, sys_id);
        }

        unsafe {
            (*self.ctxt).inSubset = 0;
        }
        Ok(())
    }

    /// Fire `entityDecl` with the cursor positioned at the declaration's END
    /// (upstream fires it inline from `xmlParseEntityDecl`).
    #[allow(clippy::too_many_arguments)]
    fn fire_entity_decl(
        &mut self,
        name_cstr: *const xmlChar,
        etype: c_int,
        pub_c: *const xmlChar,
        sys_c: *const xmlChar,
        content: *mut xmlChar,
        decl_end_abs: Option<usize>,
    ) {
        if self.is_sax_disabled() {
            return;
        }
        unsafe {
            let (line, col, saved) = self.tokenizer.input_mut().current_ref().pos();
            if let Some(abs) = decl_end_abs {
                self.tokenizer
                    .input_mut()
                    .current()
                    .set_diagnostic_position(abs, line, col);
            }
            self.publish_input_window();
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;
            SaxDispatcher::entity_decl(sax, ctx, name_cstr, etype, pub_c, sys_c, content);
            if decl_end_abs.is_some() {
                self.tokenizer
                    .input_mut()
                    .current()
                    .set_diagnostic_position(saved, line, col);
                self.publish_input_window();
            }
        }
    }

    /// Fire `externalSubset` with the given identifiers (upstream passes
    /// `ctxt->intSubName, ctxt->extSubSystem, ctxt->extSubURI`).
    pub(crate) fn fire_external_subset(
        &mut self,
        root_name: &[u8],
        ext_id: Option<&[u8]>,
        sys_id: Option<&[u8]>,
    ) {
        if self.is_sax_disabled() {
            return;
        }
        let name_cstr = if root_name.is_empty() {
            ptr::null()
        } else {
            Self::vec_to_cstr_null(root_name)
        };
        let ext_cstr = ext_id.map(Self::vec_to_cstr_null).unwrap_or(ptr::null());
        let sys_cstr = sys_id.map(Self::vec_to_cstr_null).unwrap_or(ptr::null());
        unsafe {
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;
            SaxDispatcher::external_subset(sax, ctx, name_cstr, ext_cstr, sys_cstr);
        }
        if !name_cstr.is_null() {
            unsafe { crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void) };
        }
        if !ext_cstr.is_null() {
            unsafe { crate::libxml2::abi::allocator::xmlFreeImpl(ext_cstr as *mut c_void) };
        }
        if !sys_cstr.is_null() {
            unsafe { crate::libxml2::abi::allocator::xmlFreeImpl(sys_cstr as *mut c_void) };
        }
    }

    /// Parse the internal DTD subset (content between `[` and `]`).
    ///
    /// Scans for `<!ELEMENT`, `<!ENTITY`, `<!ATTLIST`, `<!NOTATION`
    /// declarations plus comments and PIs, and populates the DTD's
    /// declaration hash tables so that validation and serialization work.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` whose
    ///   `myDoc` is NULL or a valid `_xmlDoc`; when non-NULL its `intSubset`
    ///   must be NULL or a valid `_xmlDtd` (the DTD is passed to the
    ///   `parse_*_decl` helpers, which require it valid and non-NULL).
    pub(crate) fn parse_internal_subset(
        &mut self,
        content: &[u8],
        abs_base: Option<usize>,
    ) -> Result<(), ()> {
        // Mark that we're parsing the DTD
        unsafe {
            (*self.ctxt).inSubset = 1;
        }

        // Extract the text between the outermost '[' and ']'.
        let Some(open) = content.iter().position(|&b| b == b'[') else {
            return Ok(());
        };
        let close = content.iter().rposition(|&b| b == b']');
        let truncated = !matches!(close, Some(close) if close > open);
        let subset: &[u8] = match close {
            Some(close) if close > open => &content[open + 1..close],
            // Truncated internal subset: a `[` without its matching `]`. The
            // declarations up to the end of the available input are still
            // scanned; a trailing unterminated declaration is a real error on a
            // terminating parse (upstream xmlParseMarkupDecl hits EOF and
            // reports it), and xmlParseInternalSubset then wraps the lot with
            // "Content error in the internal subset".
            _ => &content[open + 1..],
        };

        // The declaration registry document to register into. In a parse that
        // builds a real tree (DOM/reader) this is the document's own
        // `intSubset`. In a push/expat-compat SAX parse (`xml_parser`/ext/xml)
        // there is no real document, so unlike upstream we must not drop the
        // internal subset: internal general entities must still be registered
        // for later NOENT substitution. Heuristically pre-create the registry
        // only when the subset actually declares a general entity, mirroring
        // upstream `xmlParseEntityDecl` (parser.c: lazily keep a
        // SAX_COMPAT_MODE document + "fake" intSubset and register the entity
        // via xmlSAX2EntityDecl).
        let mut dtd = Self::current_int_subset_opt(unsafe { (*self.ctxt).myDoc });
        let subset_abs = abs_base.map(|b| b + open + 1);
        if let Some(rel) = self.process_dtd_fragment(&mut dtd, subset, 0, false, subset_abs) {
            // UPSTREAM-PARITY (parser.c xmlParseInternalSubset): the loop's
            // `else` branch raises the error and RETURNS, so the trailing
            // declaration and the `RAW != '>'` tail never run. The cursor is
            // left where that branch fired — the tokenizer's bulk subset scan
            // went to the end of the available input, so it must be rewound to
            // the stop point (`doctype-trunc-cond`: p=15, col=16).
            unsafe {
                (*self.ctxt).inSubset = 0;
            }
            if let Some(base) = subset_abs {
                self.tokenizer.move_cursor_to(base + rel);
            }
            return Err(());
        }

        // UPSTREAM-PARITY (parser.c xmlParseInternalSubset): a subset that ran
        // out of input before its `]` reports the trailing declaration's own
        // diagnostic (if it was cut off) and then
        // XML_ERR_INT_SUBSET_NOT_FINISHED. The declaration scan above is silent
        // (it only builds declarations), so surface them here.
        self.raise_truncated_subset_errors(subset, truncated)?;

        // UPSTREAM-PARITY (parser.c xmlParseInternalSubset's tail): with the
        // `]` present the loop breaks and `if (RAW != '>')` reports
        // XML_ERR_DOCTYPE_NOT_FINISHED — AFTER the declarations just parsed
        // (`doctype-trunc-seq` fires `elementDecl` and only then the code-61
        // error).
        if !truncated {
            let after = close.map_or(&[][..], |c| trim_ascii(&content[c + 1..]));
            if !after.starts_with(b">") {
                self.raise_error_now(
                    XML_FROM_PARSER,
                    crate::libxml2::abi::types::XML_ERR_DOCTYPE_NOT_FINISHED,
                    xmlErrorLevel::XML_ERR_FATAL as c_int,
                    "DOCTYPE improperly terminated\n".to_string(),
                    None,
                    None,
                    None,
                    0,
                );
                unsafe {
                    (*self.ctxt).inSubset = 0;
                }
                return Err(());
            }
        }

        unsafe {
            (*self.ctxt).inSubset = 0;
        }

        Ok(())
    }

    /// Upstream `xmlParseInternalSubset`'s diagnostics for a subset cut off by
    /// the end of the input.
    ///
    /// The trailing markup declaration, when IT too was cut off, reports its
    /// own error first (upstream `xmlParseMarkupDecl` runs the declaration's
    /// parser, which hits EOF); then the subset loop's
    /// `cur >= end` check raises XML_ERR_INT_SUBSET_NOT_FINISHED. A subset that
    /// ran out of input with its last declaration COMPLETE reports only the
    /// wrapper (`doctype-unterminated`). Returns `Err(())` so the caller marks
    /// the document not well-formed (the oracle's errNo = 118).
    fn raise_truncated_subset_errors(&mut self, subset: &[u8], truncated: bool) -> Result<(), ()> {
        if !truncated {
            return Ok(());
        }
        if let Some((kind, body, name)) = last_truncated_declaration(subset) {
            let fatal = |this: &mut Self, code: c_int, msg: String, str1: Option<Vec<u8>>| {
                this.raise_error_now(
                    XML_FROM_PARSER,
                    code,
                    xmlErrorLevel::XML_ERR_FATAL as c_int,
                    msg,
                    str1,
                    None,
                    None,
                    0,
                );
            };
            match kind {
                DeclKind::Comment => {
                    fatal(
                        self,
                        crate::libxml2::abi::types::XML_ERR_COMMENT_NOT_FINISHED,
                        "Comment not terminated\n".to_string(),
                        None,
                    );
                }
                DeclKind::Element => {
                    // The declaration is `<!ELEMENT name <model...` with the
                    // `>` missing. Which failure upstream reports depends on how
                    // far the content model got.
                    let trimmed = trim_ascii(&body[b"ELEMENT".len()..]);
                    let name_len = cp_name_len(trimmed);
                    if name_len == 0 {
                        // No element name: xmlParseElementDecl reports
                        // "no name for Element" (NAME_REQUIRED); not modelled.
                    } else {
                        let after_name = trim_ascii(&trimmed[name_len..]);
                        if after_name.is_empty() {
                            // Name only, then EOF: the mandatory blank and the
                            // content model are both missing.
                            fatal(
                                self,
                                XML_ERR_SPACE_REQUIRED,
                                "Space required after the element name\n".to_string(),
                                None,
                            );
                            fatal(
                                self,
                                XML_ERR_ELEMCONTENT_NOT_STARTED,
                                "xmlParseElementDecl: 'EMPTY', 'ANY' or '(' expected\n".to_string(),
                                None,
                            );
                        } else if after_name[0] == b'(' {
                            let model = &after_name[1..];
                            let has_close = model.contains(&b')');
                            if !has_close {
                                if model.starts_with(b"#PCDATA") {
                                    fatal(
                                        self,
                                        XML_ERR_MIXED_NOT_STARTED,
                                        "MixedContentDecl : '|' or ')*' expected\n".to_string(),
                                        None,
                                    );
                                } else {
                                    fatal(
                                        self,
                                        XML_ERR_ELEMCONTENT_NOT_FINISHED,
                                        "ContentDecl : ',' '|' or ')' expected\n".to_string(),
                                        None,
                                    );
                                }
                            }
                        }
                    }
                }
                DeclKind::Entity => {
                    // upstream xmlParseEntityValue: the value's closing quote is
                    // missing, so the first error carries NO message at all
                    // (rendered "(null)"), then xmlParseEntityDecl names the
                    // entity.
                    fatal(
                        self,
                        XML_ERR_ENTITY_NOT_FINISHED,
                        "(null)".to_string(),
                        None,
                    );
                    fatal(
                        self,
                        XML_ERR_ENTITY_NOT_FINISHED,
                        format!(
                            "xmlParseEntityDecl: entity {} not terminated\n",
                            String::from_utf8_lossy(name.unwrap_or(b""))
                        ),
                        Some(name.unwrap_or(b"").to_vec()),
                    );
                }
                DeclKind::Other => {}
            }
        }
        self.raise_error_now(
            XML_FROM_PARSER,
            XML_ERR_INT_SUBSET_NOT_FINISHED,
            xmlErrorLevel::XML_ERR_FATAL as c_int,
            "Content error in the internal subset\n".to_string(),
            None,
            None,
            None,
            0,
        );
        Err(())
    }

    /// Process one DTD declaration fragment (internal-subset body, external
    /// subset file, or a parameter-entity replacement text) into `dtd`.
    /// Handles the markup declarations (ELEMENT/ENTITY/ATTLIST/NOTATION),
    /// comments, PIs and parameter-entity references. PE references BETWEEN
    /// declarations expand in place (external PEs load their file); PE
    /// references inside a declaration's argument list (e.g.
    /// `<!ATTLIST th %attrs; >`) are expanded before the declaration is
    /// parsed, skipping quoted literals (an entity VALUE keeps its %refs
    /// raw — they expand at use time). `ext` selects external-subset
    /// semantics (entity declarations always register; no SAX-compat
    /// registry gating). `depth` bounds PE nesting (upstream's recursion
    /// guard for parameter entities).
    fn process_dtd_fragment(
        &mut self,
        dtd: &mut Option<*mut _xmlDtd>,
        data: &[u8],
        depth: usize,
        ext: bool,
        abs_base: Option<usize>,
    ) -> Option<usize> {
        let mut i = 0usize;
        while i < data.len() {
            while i < data.len() && data[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= data.len() {
                break;
            }
            if data[i] != b'<' {
                // Stray text outside a markup declaration: a well-formed
                // parameter-entity reference (%Name;) is the only construct
                // with parser-visible meaning here.
                // UPSTREAM-PARITY (parser.c xmlParsePERefInternal): parsing
                // a %Name; reference sets ctxt->hasPErefs BEFORE the entity
                // is resolved (line 7618) — it also fires for undeclared
                // parameter entities. The flag gates
                // xmlHandleUndeclaredEntity's fatal branch: documents whose
                // declarations may live in external parameter entities (or an
                // external subset) relax [WFC: Entity Declared] to a
                // non-fatal report, because a non-validating processor is not
                // obligated to load them.
                if data[i] == b'%' {
                    let rest = &data[i + 1..];
                    let name_len = rest.iter().take_while(|&&b| dtd_name_char(b)).count();
                    if name_len > 0 && rest.get(name_len) == Some(&b';') {
                        let pe_name = &rest[..name_len];
                        // UPSTREAM-PARITY (parser.c xmlParsePERefInternal):
                        // the reference is expanded in place when the parameter
                        // entity resolves (an external PE's file is fetched; an
                        // internal PE's replacement text is re-scanned for
                        // nested references). DOMDocument_validate_external_dtd
                        // (dom.xml `%incent;` -> dom.ent) needs the external
                        // PE's declarations to land in the internal subset.
                        //
                        // An UNRESOLVED reference is `xmlHandleUndeclaredEntity`:
                        // the raise point is just past the `;`, at the parser's
                        // column. `hasPErefs` was set first, so the
                        // severity is the warning/error branch unless the
                        // document is standalone.
                        //
                        // UPSTREAM-PARITY (parser.c xmlParsePEReference,
                        // 2.9.14): `hasPErefs` is set once the reference is
                        // dealt with, so an undeclared one sees the value
                        // before it, and an external entity that is not
                        // loaded leaves it unset. A loaded entity's content
                        // is parsed after the reference returns, with the
                        // flag set.
                        let ent = self.pe_reference_entity(pe_name);
                        if ent.is_null() {
                            let rel = i + 1 + name_len + 1;
                            let at = abs_base.map(|b| b + rel);
                            self.raise_undeclared_pe_at(pe_name, at);
                            unsafe { (*self.ctxt).hasPErefs = 1 };
                        } else {
                            if !self.pe_reference_not_loaded(ent) {
                                unsafe { (*self.ctxt).hasPErefs = 1 };
                            }
                            if depth < 10 && !dtd.is_none() {
                                self.expand_pe_reference(dtd, pe_name, depth);
                            }
                        }
                        i += 1 + name_len + 1;
                        continue;
                    }
                }
                i += 1;
                continue;
            }
            if data[i..].starts_with(b"<!--") {
                match find_subseq(&data[i..], b"-->") {
                    Some(p) => i += p + 3,
                    None => break,
                }
                continue;
            }
            if data[i..].starts_with(b"<?") {
                match find_subseq(&data[i..], b"?>") {
                    Some(p) => {
                        // A text declaration opening an external subset or
                        // entity is xmlParseTextDecl's, not a PI (2.9.14
                        // xmlParseExternalSubset, xmlParsePEReference).
                        let text_decl = ext
                            && i == 0
                            && data.starts_with(b"<?xml")
                            && data.get(5).is_some_and(u8::is_ascii_whitespace);
                        if !text_decl {
                            self.check_subset_pi(&data[i..i + p + 2], abs_base.map(|b| b + i));
                        }
                        i += p + 2;
                    }
                    None => break,
                }
                continue;
            }
            if data[i..].starts_with(b"<!") {
                // UPSTREAM-PARITY (parser.c xmlParseMarkupDecl): the dispatch is
                // on the byte after `<!`. A `[` is a CONDITIONAL SECTION, which
                // xmlParseMarkupDecl does not handle (`xmlParseConditionalSections`
                // is reached only from an EXTERNAL subset) — it falls to the
                // `default` arm, which reports XML_ERR_INT_SUBSET_NOT_FINISHED
                // (or XML_ERR_EXT_SUBSET_NOT_FINISHED for `inSubset == 2`) and
                // then `SKIP(2)`. The subset loop then re-examines the byte just
                // SKIPped over, hits its own `else` and reports the SAME error
                // again before returning for good — so a truncated `<![...`
                // yields exactly TWO code-118 records and stops the subset scan
                // at that point (court `doctype-trunc-cond`: i2=14 then i2=16).
                if data.get(i + 2) == Some(&b'[') {
                    let code = if ext {
                        crate::libxml2::abi::types::XML_ERR_EXT_SUBSET_NOT_FINISHED
                    } else {
                        crate::libxml2::abi::types::XML_ERR_INT_SUBSET_NOT_FINISHED
                    };
                    let msg = if ext {
                        "Content error in the external subset\n"
                    } else {
                        "Content error in the internal subset\n"
                    };
                    let first = abs_base.map(|b| b + i);
                    self.raise_subset_error(code, msg, first);
                    i += 2;
                    self.raise_subset_error(
                        crate::libxml2::abi::types::XML_ERR_INT_SUBSET_NOT_FINISHED,
                        "Content error in the internal subset\n",
                        abs_base.map(|b| b + i),
                    );
                    return Some(i);
                }
            }
            if data[i..].starts_with(b"<!DOCTYPE") {
                // A nested <!DOCTYPE> in an external subset / PE is an error
                // upstream; skip past the declaration end defensively.
                let rest = &data[i + 2..];
                match find_decl_end(rest) {
                    Some(gt) => i += 2 + gt + 1,
                    None => break,
                }
                continue;
            }
            if data[i..].starts_with(b"<!")
                && !data[i..].starts_with(b"<!ELEMENT")
                && !data[i..].starts_with(b"<!ATTLIST")
                && !data[i..].starts_with(b"<!ENTITY")
                && !data[i..].starts_with(b"<!NOTATION")
            {
                // Unknown markup declaration; skip past the declaration end.
                let rest = &data[i + 2..];
                match find_decl_end(rest) {
                    Some(gt) => {
                        i += 2 + gt + 1;
                        continue;
                    }
                    None => break,
                }
            }
            // A declaration start the scan reaches at the very end of the
            // fragment (e.g. a truncated `...<` or `<!` with nothing after
            // it): there is no `>` to find, so there is nothing to parse
            // (ASan fuzz: `range start index N out of range` — the slice
            // below must stay in bounds for a 1-byte tail).
            if i + 2 > data.len() {
                break;
            }
            let rest = &data[i + 2..];
            let Some(gt) = find_decl_end(rest) else {
                break;
            };
            let decl = &rest[..gt];
            let kw_end = decl
                .iter()
                .position(|&b| b.is_ascii_whitespace())
                .unwrap_or(decl.len());
            let kw = &decl[..kw_end];
            let raw_args = &decl[kw_end..];
            // Inline parameter-entity expansion (outside quoted literals).
            let expanded = if raw_args.contains(&b'%') {
                self.expand_args_pes(raw_args, depth)
            } else {
                None
            };
            let args: &[u8] = match &expanded {
                Some(v) => v.as_slice(),
                None => raw_args,
            };
            if kw.eq_ignore_ascii_case(b"ELEMENT") {
                // Upstream fires `elementDecl` from `xmlParseElementDecl`
                // whether or not a document (hence an intSubset) exists: an
                // expat-compat/external-handler parse still receives the
                // callback. Only the REGISTRATION needs the DTD, and
                // `add_element_decl` ignores a NULL one.
                let decl_end_abs = abs_base.map(|b| b + i + 2 + gt + 1);
                self.parse_element_decl((*dtd).unwrap_or(ptr::null_mut()), args, decl_end_abs);
            } else if kw.eq_ignore_ascii_case(b"ENTITY") {
                self.raise_decl_name_colon(
                    raw_args,
                    args,
                    abs_base.map(|b| b + i + 2 + kw_end),
                    true,
                );
                // UPSTREAM-PARITY (parser.c xmlParseEntityDecl): WHICH
                // declarations are registered into the parser's entity
                // table depends on whether a real document is being built.
                // Tree consumers receive every declaration through the
                // document DTD (registered here into the real intSubset).
                // Expat-compat SAX consumers (no real doc — myDoc is NULL
                // or the internal SAX_COMPAT_MODE registry) receive them
                // through the SAX entityDecl events instead; upstream
                // registers into the SAX-compat myDoc only general entities
                // with a replacement VALUE (always) and external general
                // PARSED entities when substitution was requested
                // (ctxt->replaceEntities != 0). Parameter and NDATA-unparsed
                // declarations never enter the registry — which is why an
                // external parsed entity declared WITHOUT NOENT resolves as
                // undeclared on the next reference, exactly like upstream
                // (SP-14.3.1-4, bug71592).
                let mut register = true;
                if !ext {
                    let compat_registry = unsafe {
                        let doc = (*self.ctxt).myDoc;
                        if doc.is_null() {
                            true
                        } else {
                            // SAX_COMPAT_MODE docs are marked XML_DOC_INTERNAL
                            // (see ensure_entity_registry_dtd).
                            (*doc).properties
                                & (crate::libxml2::abi::types::xmlDocProperties::XML_DOC_INTERNAL
                                    as c_int)
                                != 0
                        }
                    };
                    if compat_registry {
                        register = self.compat_entity_must_register(args);
                    }
                }
                if register && dtd.is_none() {
                    *dtd = self.ensure_entity_registry_dtd();
                }
                // Upstream `xmlParseEntityDecl` fires `entityDecl` for EVERY
                // declaration — internal, external, parameter and
                // NDATA-unparsed alike; only the REGISTRATION is conditional.
                // A NULL DTD therefore still delivers the event
                // (`inC14N5`'s external `ent2`, `doctype-entity-param`'s
                // parameter `p`). `xmlParseEntityDecl` fires BEFORE consuming
                // the declaration's `>`, so the cursor sits ON it.
                let decl_end_abs = abs_base.map(|b| b + i + 2 + gt);
                self.parse_entity_decl(
                    if register {
                        dtd.unwrap_or(ptr::null_mut())
                    } else {
                        ptr::null_mut()
                    },
                    args,
                    decl_end_abs,
                );
                // UPSTREAM-PARITY (parser.c xmlParseEntityDecl): when a
                // non-parameter NDATA (unparsed) external entity is
                // declared the SAX unparsedEntityDecl event fires (php
                // expat/notation handler).
                self.fire_sax_unparsed_entity_decl(args);
            } else if kw.eq_ignore_ascii_case(b"ATTLIST") {
                // The declaration is STORED only when a DTD registry exists, but
                // the `attributeDecl` callback fires regardless: upstream's
                // xmlParseAttributeListDecl needs nothing beyond the SAX handler
                // (a pure-SAX push parse has no document to register into).
                // The declaration's arguments start right after the keyword
                // (when no parameter entity was expanded into them).
                let args_abs = if expanded.is_none() {
                    abs_base.map(|b| b + i + 2 + kw_end)
                } else {
                    None
                };
                self.parse_attlist_decl(dtd.unwrap_or(ptr::null_mut()), args, args_abs);
                // UPSTREAM-PARITY (parser.c xmlParseAttributeListDecl):
                // defaults land in ctxt->attsDefault regardless of a
                // document tree (SP-14.3.1-4, bug35447).
                self.collect_attlist_defaults(args);
            } else if kw.eq_ignore_ascii_case(b"NOTATION") {
                self.raise_decl_name_colon(
                    raw_args,
                    args,
                    abs_base.map(|b| b + i + 2 + kw_end),
                    false,
                );
                if let Some(d) = *dtd {
                    Self::parse_notation_decl(d, args);
                }
                // UPSTREAM-PARITY (parser.c xmlParseNotationDecl): the
                // SAX notationDecl event fires for a DTD notation.
                self.fire_sax_notation_decl(args);
            }
            i += 2 + gt + 1;
        }
        None
    }

    /// Raise one internal/external-subset content error at an absolute byte
    /// position (`None` = the current cursor).
    /// Raise one diagnostic at `pos` when it is known, else at the current
    /// position.
    #[allow(clippy::too_many_arguments)]
    fn raise_maybe_at(
        &mut self,
        domain: c_int,
        code: c_int,
        level: xmlErrorLevel,
        msg: String,
        str1: Option<Vec<u8>>,
        pos: Option<usize>,
    ) {
        let level = level as c_int;
        match pos {
            Some(p) => self.raise_error_at(domain, code, level, msg, str1, None, None, 0, p),
            None => self.raise_error_now(domain, code, level, msg, str1, None, None, 0),
        }
    }

    /// 2.9.14 xmlParsePI's diagnostics for a PI in a DTD subset (`pi` runs
    /// from its `<?` to its `?>`, which starts at `at` when known): the
    /// xmlParsePITarget checks of the target, a missing target, and the
    /// blank required between the target and the data. The subset holds no
    /// PI node, so nothing else is done with it.
    fn check_subset_pi(&mut self, pi: &[u8], at: Option<usize>) {
        let body = &pi[2..];
        let starts_name = body
            .first()
            .is_some_and(|&b| b >= 0x80 || b.is_ascii_alphabetic() || b == b'_' || b == b':');
        let (target, end) = if starts_name {
            leading_decl_name(body)
        } else {
            (&body[..0], 0)
        };
        let after = at.map(|a| a + 2 + end);
        if target.is_empty() {
            self.raise_maybe_at(
                XML_FROM_PARSER,
                XML_ERR_PI_NOT_STARTED,
                xmlErrorLevel::XML_ERR_FATAL,
                "xmlParsePI : no target name\n".to_string(),
                None,
                after,
            );
            return;
        }
        let xml_prefixed = target.len() >= 3 && target[..3].eq_ignore_ascii_case(b"xml");
        if xml_prefixed && target == b"xml" {
            self.raise_maybe_at(
                XML_FROM_PARSER,
                XML_ERR_RESERVED_XML_NAME,
                xmlErrorLevel::XML_ERR_FATAL,
                "XML declaration allowed only at the start of the document\n".to_string(),
                None,
                after,
            );
        } else if xml_prefixed && target.len() == 3 {
            self.raise_maybe_at(
                XML_FROM_PARSER,
                XML_ERR_RESERVED_XML_NAME,
                xmlErrorLevel::XML_ERR_FATAL,
                "Invalid PI name\n".to_string(),
                None,
                after,
            );
        } else {
            if xml_prefixed && target != b"xml-stylesheet" && target != b"xml-model" {
                self.raise_maybe_at(
                    XML_FROM_PARSER,
                    XML_ERR_RESERVED_XML_NAME,
                    xmlErrorLevel::XML_ERR_WARNING,
                    "xmlParsePITarget: invalid name prefix 'xml'\n".to_string(),
                    None,
                    after,
                );
            }
            if target.contains(&b':') {
                self.raise_maybe_at(
                    XML_FROM_NAMESPACE,
                    XML_NS_ERR_COLON,
                    xmlErrorLevel::XML_ERR_ERROR,
                    format!(
                        "colons are forbidden from PI names '{}'\n",
                        String::from_utf8_lossy(target)
                    ),
                    Some(target.to_vec()),
                    after,
                );
            }
        }
        let rest = &body[end..];
        if !rest.starts_with(b"?>") && !rest.first().is_some_and(u8::is_ascii_whitespace) {
            self.raise_maybe_at(
                XML_FROM_PARSER,
                XML_ERR_SPACE_REQUIRED,
                xmlErrorLevel::XML_ERR_FATAL,
                format!(
                    "ParsePI: PI {} space expected\n",
                    String::from_utf8_lossy(target)
                ),
                Some(target.to_vec()),
                after,
            );
        }
    }

    /// 2.9.14 xmlParseEntityDecl / xmlParseNotationDecl: a declared name with
    /// a colon is xmlNsErr(XML_NS_ERR_COLON), a namespace-domain error raised
    /// just after the name. `raw_args` are
    /// the declaration's arguments as written, starting at `raw_abs`; `args`
    /// the same after parameter-entity expansion.
    fn raise_decl_name_colon(
        &mut self,
        raw_args: &[u8],
        args: &[u8],
        raw_abs: Option<usize>,
        entity: bool,
    ) {
        let off = if entity { entity_name_offset(args) } else { 0 };
        let (name, _) = leading_decl_name(&args[off..]);
        if !name.contains(&b':') {
            return;
        }
        // The position in the declaration as written, unless a parameter
        // entity supplied the name (then the current position).
        let raw_off = if entity {
            entity_name_offset(raw_args)
        } else {
            0
        };
        let (raw_name, raw_end) = leading_decl_name(&raw_args[raw_off..]);
        let pos = raw_abs
            .filter(|_| raw_name == name)
            .map(|b| b + raw_off + raw_end);
        let what = if entity { "entities" } else { "notation" };
        let msg = format!(
            "colons are forbidden from {what} names '{}'\n",
            String::from_utf8_lossy(name)
        );
        self.raise_maybe_at(
            XML_FROM_NAMESPACE,
            XML_NS_ERR_COLON,
            xmlErrorLevel::XML_ERR_ERROR,
            msg,
            Some(name.to_vec()),
            pos,
        );
    }

    fn raise_subset_error(&mut self, code: c_int, msg: &str, at: Option<usize>) {
        match at {
            Some(pos) => self.raise_error_at(
                XML_FROM_PARSER,
                code,
                xmlErrorLevel::XML_ERR_FATAL as c_int,
                msg.to_string(),
                None,
                None,
                None,
                0,
                pos,
            ),
            None => self.raise_error_now(
                XML_FROM_PARSER,
                code,
                xmlErrorLevel::XML_ERR_FATAL as c_int,
                msg.to_string(),
                None,
                None,
                None,
                0,
            ),
        }
    }

    /// Expand a decl-level `%name;` reference: fetch the parameter entity
    /// (internal replacement text or external file) and process its content
    /// as a declaration fragment into `dtd`.
    ///
    /// Upstream `xmlParsePERefInternal`'s SAX lookup
    /// (`sax->getParameterEntity`) restricted to whether the entity RESOLVED:
    /// a NULL result is `xmlHandleUndeclaredEntity`, a non-NULL one is
    /// expanded. `getParameterEntity` looks ONLY at `intSubset->pentities` (and
    /// the external subset), so a general entity of the same name does not
    /// resolve here.
    fn pe_reference_entity(&self, name: &[u8]) -> *mut _xmlEntity {
        let doc = unsafe { (*self.ctxt).myDoc };
        if doc.is_null() {
            return ptr::null_mut();
        }
        let name_cstr = Self::vec_to_cstr_null(name);
        let ent = unsafe { crate::libxml2::xml::entities::get_parameter_entity(doc, name_cstr) };
        if !name_cstr.is_null() {
            unsafe {
                crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
            }
        }
        ent
    }

    fn expand_pe_reference(&mut self, dtd: &mut Option<*mut _xmlDtd>, name: &[u8], depth: usize) {
        let doc = unsafe { (*self.ctxt).myDoc };
        if doc.is_null() {
            return;
        }
        let name_cstr = Self::vec_to_cstr_null(name);
        let ent = unsafe { crate::libxml2::xml::entities::get_parameter_entity(doc, name_cstr) };
        if ent.is_null() {
            // The name was only needed for the lookup (Phase 16 ASan fuzz
            // fix).
            if !name_cstr.is_null() {
                unsafe {
                    crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
                }
            }
            return;
        }
        unsafe {
            use crate::libxml2::abi::types::xmlEntityType::*;
            match (*ent).etype {
                t if t == XML_INTERNAL_PARAMETER_ENTITY as c_int => {
                    let c = (*ent).content;
                    if !c.is_null() {
                        let len = crate::libxml2::abi::exports_xml2::xmlStrlen(c);
                        let text = core::slice::from_raw_parts(c, len as usize);
                        let _ = self.process_dtd_fragment(dtd, text, depth + 1, false, None);
                    }
                }
                t if t == XML_EXTERNAL_PARAMETER_ENTITY as c_int => {
                    // UPSTREAM-PARITY (parser.c xmlParsePEReference, libxml2
                    // 2.9.14): an external parameter entity is loaded only
                    // when the parse asks for entities or the DTD, through
                    // xmlNewEntityInputStream -> xmlLoadExternalEntity(
                    // ent->URI, ent->ExternalID, ctxt), so php's entity loader
                    // sees it. A failed load is the loader's to report.
                    let c = &*self.ctxt;
                    let wanted = (c.options
                        & (XML_PARSE_NOENT
                            | crate::libxml2::abi::types::XML_PARSE_DTDVALID
                            | crate::libxml2::abi::types::XML_PARSE_DTDLOAD
                            | crate::libxml2::abi::types::XML_PARSE_DTDATTR))
                        != 0
                        || c.replaceEntities != 0
                        || c.validate != 0;
                    let url = if (*ent).URI.is_null() {
                        (*ent).SystemID
                    } else {
                        (*ent).URI
                    };
                    if wanted && !url.is_null() {
                        let loaded = crate::libxml2::abi::exports_parser::xmlLoadExternalEntity(
                            url as *const c_char,
                            (*ent).ExternalID as *const c_char,
                            self.ctxt,
                        );
                        if !loaded.is_null() {
                            let (content, filename) = Self::take_loaded_input(loaded);
                            let outer_base = self.entity_base.replace(filename.map(|mut f| {
                                f.push(0);
                                f
                            }));
                            let _ = self.process_dtd_fragment(dtd, &content, depth + 1, true, None);
                            self.entity_base = outer_base;
                        }
                    }
                }
                _ => {}
            }
            // The name was only needed for the lookup (Phase 16 ASan fuzz
            // fix).
            if !name_cstr.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
            }
        }
    }

    /// Expand parameter-entity references in a declaration's argument list,
    /// skipping quoted literals (an entity value stores its %refs raw).
    /// Returns None when nothing was expanded.
    fn expand_args_pes(&self, args: &[u8], depth: usize) -> Option<Vec<u8>> {
        if depth >= 10 {
            return None;
        }
        let doc = unsafe { (*self.ctxt).myDoc };
        if doc.is_null() {
            return None;
        }
        let mut out: Vec<u8> = Vec::with_capacity(args.len());
        let mut changed = false;
        let mut i = 0usize;
        while i < args.len() {
            match args[i] {
                b'\'' | b'"' => {
                    let q = args[i];
                    out.push(q);
                    i += 1;
                    while i < args.len() && args[i] != q {
                        out.push(args[i]);
                        i += 1;
                    }
                    if i < args.len() {
                        out.push(args[i]);
                        i += 1;
                    }
                }
                b'%' => {
                    let rest = &args[i + 1..];
                    let name_len = rest.iter().take_while(|&&b| dtd_name_char(b)).count();
                    if name_len > 0 && rest.get(name_len) == Some(&b';') {
                        let pe_name = &rest[..name_len];
                        let name_cstr = Self::vec_to_cstr_null(pe_name);
                        let ent = unsafe {
                            crate::libxml2::xml::entities::get_parameter_entity(doc, name_cstr)
                        };
                        // The name was only needed for the lookup (Phase 16
                        // ASan fuzz fix).
                        if !name_cstr.is_null() {
                            unsafe {
                                crate::libxml2::abi::allocator::xmlFreeImpl(
                                    name_cstr as *mut c_void,
                                );
                            }
                        }
                        let expanded: Option<Vec<u8>> = if !ent.is_null() {
                            let e = unsafe { &*ent };
                            use crate::libxml2::abi::types::xmlEntityType::*;
                            match e.etype {
                                t if t == XML_INTERNAL_PARAMETER_ENTITY as c_int => {
                                    if e.content.is_null() {
                                        None
                                    } else {
                                        let len = unsafe {
                                            crate::libxml2::abi::exports_xml2::xmlStrlen(e.content)
                                        };
                                        let text: &[u8] = unsafe {
                                            core::slice::from_raw_parts(e.content, len as usize)
                                        };
                                        // Nested refs expand recursively; the
                                        // whole replacement text is spliced in
                                        // place of the reference.
                                        Some(
                                            self.expand_args_pes(text, depth + 1)
                                                .unwrap_or_else(|| text.to_vec()),
                                        )
                                    }
                                }
                                _ => None,
                            }
                        } else {
                            None
                        };
                        match expanded {
                            Some(v) => {
                                out.extend_from_slice(&v);
                                changed = true;
                            }
                            None => {
                                out.extend_from_slice(&args[i..i + 1 + name_len + 1]);
                            }
                        }
                        i += 1 + name_len + 1;
                        continue;
                    }
                    out.push(args[i]);
                    i += 1;
                }
                _ => {
                    out.push(args[i]);
                    i += 1;
                }
            }
        }
        if changed {
            Some(out)
        } else {
            None
        }
    }

    /// Return the document's current `intSubset`, or None when absent.
    fn current_int_subset_opt(doc: *mut _xmlDoc) -> Option<*mut _xmlDtd> {
        if doc.is_null() {
            return None;
        }
        unsafe {
            let s = (*doc).intSubset;
            if s.is_null() {
                None
            } else {
                Some(s)
            }
        }
    }

    /// Split a decl argument string into its (leading) name and optional
    /// SYSTEM/PUBLIC ids: `(name, pub, sys)` with `name` always present.
    fn split_dtd_name_ids(
        args: &[u8],
        _base_candidates: bool,
    ) -> (Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>) {
        let a = args.trim_ascii_start();
        let name_end = a
            .iter()
            .position(|&b| b.is_ascii_whitespace())
            .unwrap_or(a.len());
        let name = a[..name_end].to_vec();
        let tail = a[name_end..].trim_ascii_start();
        let span = tail;
        let (public_id, sys) = if span.starts_with(b"PUBLIC") {
            match split_two_quoted(&span[6..]) {
                (Some(p), Some(s)) => (Some(p.to_vec()), Some(s.to_vec())),
                (Some(p), None) => (Some(p.to_vec()), None),
                _ => (None, None),
            }
        } else if span.starts_with(b"SYSTEM") {
            match read_quoted(&span[6..]) {
                Some(s) => (None, Some(s.to_vec())),
                None => (None, None),
            }
        } else {
            (None, None)
        };
        (name, public_id, sys)
    }

    /// Fire the SAX `notationDecl` callback for a `<!NOTATION ...>` decl whose
    /// argument text is `args` (everything after the leading `NOTATION` keyword).
    /// Mirrors upstream `xmlParseNotationDecl` (SAX `notationDecl`).
    fn fire_sax_notation_decl(&self, args: &[u8]) {
        if self.sax_blocked() || self.below_delivery_boundary() {
            return;
        }
        unsafe {
            let sax = &*(*self.ctxt).sax;
            if sax.notationDecl.is_none() {
                return;
            }
            let ctx = (*self.ctxt).userData;
            let (name, public_id, sys) = Self::split_dtd_name_ids(args, false);
            if name.is_empty() {
                return;
            }
            let name_c = Self::vec_to_cstr_null(&name);
            let pub_c = public_id
                .as_deref()
                .map(Self::vec_to_cstr_null)
                .unwrap_or(ptr::null());
            let sys_c = sys
                .as_deref()
                .map(Self::vec_to_cstr_null)
                .unwrap_or(ptr::null());
            SaxDispatcher::notation_decl(sax, ctx, name_c, pub_c, sys_c);
            crate::libxml2::abi::allocator::xmlFreeImpl(name_c as *mut c_void);
            if !pub_c.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(pub_c as *mut c_void);
            }
            if !sys_c.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(sys_c as *mut c_void);
            }
        }
    }

    /// Fire the SAX `unparsedEntityDecl` callback when an NDATA (unparsed)
    /// external general entity declaration is parsed.
    /// Mirrors upstream `xmlParseEntityDecl` NDATA branch.
    fn fire_sax_unparsed_entity_decl(&self, args: &[u8]) {
        if self.sax_blocked() || self.below_delivery_boundary() {
            return;
        }
        unsafe {
            let sax = &*(*self.ctxt).sax;
            if sax.unparsedEntityDecl.is_none() {
                return;
            }
            let a = args.trim_ascii_start();
            // Parameter entities can never be unparsed (NDATA).
            if a.starts_with(b"%") {
                return;
            }
            let (name, _, _) = Self::split_dtd_name_ids(args, true);
            if name.is_empty() {
                return;
            }
            let (has_ndata, notation) = find_ndata_notation(a);
            if !has_ndata {
                return;
            }
            let (_, public_id, sys2) = Self::split_dtd_name_ids(args, true);
            // Only unparsed EXTERNAL entities fire this event; require a
            // SYSTEM or PUBLIC id. (`notation` may be empty when the notation
            // name is elided.)
            if sys2.is_none() && public_id.is_none() {
                return;
            }
            let ctx = (*self.ctxt).userData;
            let name_c = Self::vec_to_cstr_null(&name);
            let pub_c = public_id
                .as_deref()
                .map(Self::vec_to_cstr_null)
                .unwrap_or(ptr::null());
            let sys_c = sys2
                .as_deref()
                .map(Self::vec_to_cstr_null)
                .unwrap_or(ptr::null());
            let notation_c = notation.map(Self::vec_to_cstr_null).unwrap_or(ptr::null());
            SaxDispatcher::unparsed_entity_decl(sax, ctx, name_c, pub_c, sys_c, notation_c);
            crate::libxml2::abi::allocator::xmlFreeImpl(name_c as *mut c_void);
            if !pub_c.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(pub_c as *mut c_void);
            }
            if !sys_c.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(sys_c as *mut c_void);
            }
            if !notation_c.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(notation_c as *mut c_void);
            }
        }
    }

    /// Ensure a DTD to register internal general entities into.
    ///
    /// When a real document tree exists this is its `intSubset`. Otherwise
    /// (expat-compat SAX parse such as PHP `ext/xml`) we lazily keep an
    /// internal SAX-compatibility-mode document on `ctxt->myDoc` exactly like
    /// upstream `xmlParseEntityDecl` (parser.c): marked `XML_DOC_INTERNAL`, with
    /// a `"fake"` intSubset, so later `xmlGetDocEntity`/PHP's compat `getEntity`
    /// still resolves NOENT-substituted entities that the SAX consumer never
    /// renders as a tree.
    fn ensure_entity_registry_dtd(&mut self) -> Option<*mut _xmlDtd> {
        unsafe {
            let ctxt = self.ctxt;
            let doc = (*ctxt).myDoc;
            let doc = if doc.is_null() {
                let d = crate::libxml2::xml::tree::new_doc(
                    c"SAX compatibility mode document".as_ptr() as *const xmlChar,
                );
                if d.is_null() {
                    return None;
                }
                // An internal, parser-owned document (never handed to the
                // SAX consumer; upstream `xmlNewDoc(SAX_COMPAT_MODE)` + `
                // properties = XML_DOC_INTERNAL`).
                (*d).properties |=
                    crate::libxml2::abi::types::xmlDocProperties::XML_DOC_INTERNAL as c_int;
                (*ctxt).myDoc = d;
                // Record ownership so free_parser_ctxt reclaims this exact
                // document without dereferencing a caller-freed myDoc.
                crate::libxml2::xml::parser::helpers::mark_internal_doc(ctxt);
                d
            } else {
                doc
            };
            if (*doc).intSubset.is_null() {
                let sd = crate::libxml2::xml::dtd::create_int_subset(
                    doc,
                    c"fake".as_ptr() as *const xmlChar,
                    ptr::null(),
                    ptr::null(),
                );
                if sd.is_null() {
                    return None;
                }
            }
            Some((*doc).intSubset)
        }
    }

    /// Parse a `<!ELEMENT name contentmodel>` declaration.
    ///
    /// # Safety
    ///
    /// - `dtd` must be a valid, non-NULL `_xmlDtd` whose hash tables are
    ///   initialized (`dtd::add_element_decl` may insert into them); `args`
    ///   is a byte slice owned by the caller, live for the call; the
    ///   temporary `name_cstr` is freed before returning.
    fn parse_element_decl(&mut self, dtd: *mut _xmlDtd, args: &[u8], decl_end_abs: Option<usize>) {
        let args = trim_ascii(args);
        if args.is_empty() {
            return;
        }
        let name_end = args
            .iter()
            .position(|&b| b.is_ascii_whitespace())
            .unwrap_or(args.len());
        let name = &args[..name_end];
        let model = trim_ascii(&args[name_end..]);
        if name.is_empty() || model.is_empty() {
            return;
        }
        let name_cstr = Self::vec_to_cstr_null(name);
        // UPSTREAM-PARITY (parser.c xmlParseElementDecl): build the declaration,
        // report it through `sax->elementDecl`, and only then record it. The
        // default handler is a deliberate no-op here and the tables are filled
        // directly below, so a CUSTOM handler sees exactly the callback upstream
        // sends — which is what the oracle-shadow court's `elementDecl` lines
        // check.
        let announced: Option<(c_int, *mut _xmlElementContent)> =
            if model.eq_ignore_ascii_case(b"EMPTY") {
                Some((XML_ELEMENT_TYPE_EMPTY as c_int, ptr::null_mut()))
            } else if model.eq_ignore_ascii_case(b"ANY") {
                Some((XML_ELEMENT_TYPE_ANY as c_int, ptr::null_mut()))
            } else if model.starts_with(b"(") {
                let (content, is_mixed) = Self::parse_content_model(model);
                let etype = if is_mixed {
                    XML_ELEMENT_TYPE_MIXED as c_int
                } else {
                    XML_ELEMENT_TYPE_ELEMENT as c_int
                };
                Some((etype, content))
            } else {
                // UPSTREAM-PARITY (parser.c xmlParseElementDecl): a content
                // model that does not start with EMPTY, ANY or '(' is a fatal
                // error ("xmlParseElementDecl: 'EMPTY', 'ANY' or '(' expected").
                // Previously the declaration was silently dropped, so
                // <!ELEMENT b HONKEY> compiled instead of raising DTDParseError.
                self.raise_error_now(
                    XML_FROM_PARSER,
                    XML_ERR_ELEMCONTENT_NOT_STARTED,
                    xmlErrorLevel::XML_ERR_FATAL as c_int,
                    "xmlParseElementDecl: 'EMPTY', 'ANY' or '(' expected\n".to_string(),
                    Some(name.to_vec()),
                    None,
                    None,
                    0,
                );
                None
            };
        unsafe {
            if let Some((etype, content)) = announced {
                if !self.is_sax_disabled() {
                    // Upstream fires the callback with the input at the END of
                    // the declaration (`xmlParseElementDecl` has already
                    // consumed its `>`); the push driver's subset scan is
                    // slice-based, so it repositions the published window for
                    // the dispatch.
                    let (line, col, saved) = self.tokenizer.input_mut().current_ref().pos();
                    if let Some(abs) = decl_end_abs {
                        self.tokenizer
                            .input_mut()
                            .current()
                            .set_diagnostic_position(abs, line, col);
                    }
                    self.publish_input_window();
                    let sax = &*(*self.ctxt).sax;
                    let ctx = (*self.ctxt).userData;
                    SaxDispatcher::element_decl(sax, ctx, name_cstr, etype, content);
                    if decl_end_abs.is_some() {
                        self.tokenizer
                            .input_mut()
                            .current()
                            .set_diagnostic_position(saved, line, col);
                        self.publish_input_window();
                    }
                }
                let _ = crate::libxml2::xml::dtd::add_element_decl(dtd, name_cstr, etype, content);
            }
            crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
        }
    }

    /// Parse a content model: `( cp (','|'|') cp ... ) ('?'|'*'|'+')?`.
    ///
    /// Returns the content-model tree and whether it is a mixed model
    /// (contains `#PCDATA`).
    ///
    /// # Safety
    ///
    /// - `s` is a byte slice owned by the caller, live for the call; the
    ///   returned tree is dereferenced to inspect its `type_` field and must
    ///   be valid (it comes from `parse_cp`, which returns only NULL or a
    ///   valid tree).
    fn parse_content_model(s: &[u8]) -> (*mut _xmlElementContent, bool) {
        let mut idx = 0usize;
        let tree = Self::parse_cp(s, &mut idx);
        if tree.is_null() {
            return (ptr::null_mut(), false);
        }
        // UPSTREAM-PARITY (parser.c xmlParseElementDecl): the declaration is
        // MIXED when the content model starts with `(#PCDATA`, not merely when
        // its tree happens to have a PCDATA root — `(#PCDATA|b)*` is an OR
        // group that is still XML_ELEMENT_TYPE_MIXED (`doctype-subset-mixed`
        // pins type=3 with that exact tree).
        let mixed = s
            .get(1..8)
            .is_some_and(|w| w.eq_ignore_ascii_case(b"#PCDATA"));
        (tree, mixed)
    }

    /// Parse a single content particle (recursive).
    ///
    /// # Safety
    ///
    /// - `s` is a byte slice owned by the caller; `idx` is a valid writable
    ///   index into `s`; the returned `_xmlElementContent` tree is built from
    ///   `dtd::create_content_model` allocations and is acyclic (each
    ///   `c1`/`c2` child is a fresh node); group construction writes
    ///   `c1`/`c2`/`parent`/`ocur` on freshly allocated nodes.
    fn parse_cp(s: &[u8], idx: &mut usize) -> *mut _xmlElementContent {
        skip_ws(s, idx);
        if *idx >= s.len() || s[*idx] != b'(' {
            // A name particle.
            let name = read_name(s, idx);
            if name.is_empty() {
                return ptr::null_mut();
            }
            let name_c = Self::vec_to_cstr_null(name);
            let node = unsafe {
                crate::libxml2::xml::dtd::create_content_model(
                    name_c,
                    XML_ELEMENT_CONTENT_ELEMENT as c_int,
                )
            };
            // create_content_model xml_strdup's the name; the transient is
            // transient (Phase 16 ASan fuzz fix).
            if !name_c.is_null() {
                unsafe {
                    crate::libxml2::abi::allocator::xmlFreeImpl(name_c as *mut c_void);
                }
            }
            apply_occurrence(node, s, idx);
            return node;
        }
        // Group: '(' cp (sep cp)* ')' occ?
        *idx += 1; // consume '('
        skip_ws(s, idx);

        // Mixed content: (#PCDATA) or (#PCDATA | name | ...)
        let first_is_pcdata = s[*idx..].starts_with(b"#PCDATA");
        if first_is_pcdata {
            let pcdata = unsafe {
                crate::libxml2::xml::dtd::create_content_model(
                    ptr::null(),
                    XML_ELEMENT_CONTENT_PCDATA as c_int,
                )
            };
            *idx += 7; // consume "#PCDATA"
            skip_ws(s, idx);
            let mut items: Vec<*mut _xmlElementContent> = vec![pcdata];
            let mut group_type = XML_ELEMENT_CONTENT_OR as c_int;
            let mut seen_sep = false;
            loop {
                skip_ws(s, idx);
                if *idx >= s.len() {
                    break;
                }
                let c = s[*idx];
                if c == b')' {
                    *idx += 1;
                    break;
                }
                if c == b'|' || c == b',' {
                    if !seen_sep {
                        seen_sep = true;
                        group_type = if c == b'|' {
                            XML_ELEMENT_CONTENT_OR as c_int
                        } else {
                            XML_ELEMENT_CONTENT_SEQ as c_int
                        };
                    }
                    *idx += 1;
                    skip_ws(s, idx);
                    let child = Self::parse_cp(s, idx);
                    if child.is_null() {
                        break;
                    }
                    items.push(child);
                    continue;
                }
                break;
            }
            // Build a left-leaning chain so the dump flattens to
            // `(#PCDATA | a | b)`.
            let mut node = items[0];
            for item in &items[1..] {
                let group = unsafe {
                    crate::libxml2::xml::dtd::create_content_model(ptr::null(), group_type)
                };
                unsafe {
                    (*group).c1 = node;
                    (*node).parent = group;
                    (*group).c2 = *item;
                    (*(*item)).parent = group;
                    (*group).ocur = XML_ELEMENT_CONTENT_ONCE as c_int;
                }
                node = group;
            }
            apply_occurrence(node, s, idx);
            return node;
        }

        // Element-content group: (a, b, c) or (a | b | c), possibly nested.
        let mut items: Vec<*mut _xmlElementContent> = Vec::new();
        let mut sep: u8 = 0;
        loop {
            skip_ws(s, idx);
            if *idx >= s.len() {
                break;
            }
            let c = s[*idx];
            if c == b')' {
                *idx += 1;
                break;
            }
            if c == b',' || c == b'|' {
                // Record the first separator; the grammar is
                // `cp (sep cp)*`, so the separator precedes each child after
                // the first (XSD/DTD forbid mixing `,` and `|` in one group,
                // but the parser keeps the first just as upstream does).
                if sep == 0 {
                    sep = c;
                }
                *idx += 1;
                continue;
            }
            let child = Self::parse_cp(s, idx);
            if child.is_null() {
                break;
            }
            items.push(child);
        }
        if items.is_empty() {
            return ptr::null_mut();
        }
        let group_type = if sep == b'|' {
            XML_ELEMENT_CONTENT_OR as c_int
        } else {
            XML_ELEMENT_CONTENT_SEQ as c_int
        };
        // Build a left-leaning chain: ((a,b),c) with OR/SEQ connectors.
        let mut node = items[0];
        for item in &items[1..] {
            let group =
                unsafe { crate::libxml2::xml::dtd::create_content_model(ptr::null(), group_type) };
            unsafe {
                (*group).c1 = node;
                (*node).parent = group;
                (*group).c2 = *item;
                (*(*item)).parent = group;
                (*group).ocur = XML_ELEMENT_CONTENT_ONCE as c_int;
            }
            node = group;
        }
        apply_occurrence(node, s, idx);
        node
    }

    /// Whether a general `<!ENTITY ...>` declaration must be registered into
    /// the expat-compat entity registry — upstream `xmlParseEntityDecl`'s SAX-
    /// mode rule (parser.c): an internal entity with a quoted VALUE registers
    /// unconditionally; an external SYSTEM/PUBLIC general PARSED entity
    /// registers only when entity substitution was requested
    /// (`ctxt->replaceEntities != 0`); parameter entities and NDATA-unparsed
    /// entities never enter the registry (their SAX `entityDecl`/
    /// `unparsedEntityDecl` events carry them to the consumer).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; `args` is a
    ///   caller-owned byte slice (the declaration body after `<!ENTITY`), live
    ///   for the call.
    fn compat_entity_must_register(&self, args: &[u8]) -> bool {
        let args = trim_ascii(args);
        if args.is_empty() {
            return false;
        }
        let mut rest = args;
        let mut is_param = false;
        if rest.starts_with(b"%") {
            is_param = true;
            rest = trim_ascii(&rest[1..]);
        }
        if is_param {
            // Parameter entities resolve through the SAX `getParameterEntity`
            // callback, never through the general-entity `getEntity`;
            // upstream keeps them out of the SAX-compat document.
            return false;
        }
        let name_end = rest
            .iter()
            .position(|&b| b.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let tail = trim_ascii(&rest[name_end..]);
        if tail.is_empty() {
            return false;
        }
        if tail.starts_with(b"SYSTEM") || tail.starts_with(b"PUBLIC") {
            // External general entity. Upstream registers it as
            // XML_EXTERNAL_GENERAL_PARSED_ENTITY only when substitution was
            // requested; an NDATA suffix makes it UNPARSED, which never
            // enters the registry (only the SAX unparsedEntityDecl event
            // fires).
            if find_ndata_notation(tail).0 {
                return false;
            }
            return unsafe { (*self.ctxt).replaceEntities } != 0;
        }
        // Internal general entity with a quoted value.
        true
    }

    /// UPSTREAM-PARITY (parser.c xmlParseTryOrFinish, libxml2 2.9.14): a
    /// reader parses through the push parser, whose loop returns at its next
    /// turn once a fatal error has disabled SAX (`errNo != XML_ERR_OK &&
    /// disableSAX == 1`), so a fatal error in the internal subset ends the
    /// parse after the DOCTYPE; the pull parser carries on into the content.
    fn push_loop_stops(&self) -> bool {
        let c = unsafe { &*self.ctxt };
        c.parseMode == crate::libxml2::abi::types::xmlParserMode::XML_PARSE_READER as c_int
            && c.errNo != 0
            && c.disableSAX == 1
    }

    /// Whether entity declarations reach the DTD through the SAX
    /// `entityDecl` (a document being built), not the SAX-compat registry
    /// (no document, or the `XML_DOC_INTERNAL` one xmlParseEntityDecl makes).
    fn registers_through_sax(&self) -> bool {
        let doc = unsafe { (*self.ctxt).myDoc };
        !doc.is_null()
            && unsafe { (*doc).properties }
                & (crate::libxml2::abi::types::xmlDocProperties::XML_DOC_INTERNAL as c_int)
                == 0
    }

    /// UPSTREAM-PARITY (parser.c xmlParsePEReference, libxml2 2.9.14): an
    /// undeclared parameter entity, "PEReference: %name; not found". It is
    /// fatal in a standalone document or one with no external subset and no
    /// parameter-entity reference before this one; else a validity error
    /// when validating, a warning otherwise, and the document is not valid.
    fn raise_undeclared_pe_at(&mut self, name: &[u8], at: Option<usize>) {
        let (code, level, domain, invalid) = unsafe {
            let c = &*self.ctxt;
            if c.standalone == 1 || (c.hasExternalSubset == 0 && c.hasPErefs == 0) {
                (
                    XML_ERR_UNDECLARED_ENTITY,
                    xmlErrorLevel::XML_ERR_FATAL,
                    XML_FROM_PARSER,
                    false,
                )
            } else if c.validate != 0 && c.vctxt.error.is_some() {
                (
                    XML_WAR_UNDECLARED_ENTITY,
                    xmlErrorLevel::XML_ERR_ERROR,
                    crate::libxml2::abi::types::XML_FROM_DTD,
                    true,
                )
            } else {
                (
                    XML_WAR_UNDECLARED_ENTITY,
                    xmlErrorLevel::XML_ERR_WARNING,
                    XML_FROM_PARSER,
                    true,
                )
            }
        };
        let msg = format!(
            "PEReference: %{}; not found\n",
            String::from_utf8_lossy(name)
        );
        let str1 = Some(name.to_vec());
        let level = level as c_int;
        match at {
            Some(pos) => self.raise_error_at(domain, code, level, msg, str1, None, None, 0, pos),
            None => self.raise_error_now(domain, code, level, msg, str1, None, None, 0),
        }
        if invalid {
            unsafe { (*self.ctxt).valid = 0 };
        }
    }

    /// Whether xmlParsePEReference (2.9.14) returns before it sets
    /// `hasPErefs` for the declared parameter entity `ent`: an external one
    /// when the parse asks for no loading.
    fn pe_reference_not_loaded(&self, ent: *mut _xmlEntity) -> bool {
        let c = unsafe { &*self.ctxt };
        (unsafe { (*ent).etype }) == XML_EXTERNAL_PARAMETER_ENTITY as c_int
            && c.options
                & (XML_PARSE_NOENT
                    | crate::libxml2::abi::types::XML_PARSE_DTDVALID
                    | crate::libxml2::abi::types::XML_PARSE_DTDLOAD
                    | crate::libxml2::abi::types::XML_PARSE_DTDATTR)
                == 0
            && c.replaceEntities == 0
            && c.validate == 0
    }

    /// UPSTREAM-PARITY (parser.c xmlParseReference, libxml2 2.9.14): an
    /// external entity that xmlParseExternalEntityPrivate cannot even start
    /// on (no URI, no public ID) is a fatal "Entity '...' failed to parse",
    /// raised after the reference.
    fn raise_entity_failed_to_parse(&mut self, ent: *mut _xmlEntity) {
        let name = unsafe { std::ffi::CStr::from_ptr((*ent).name as *const c_char) }
            .to_bytes()
            .to_vec();
        let (_, _, dpos) = self.tokenizer.current_pos();
        self.raise_error_at(
            XML_FROM_PARSER,
            XML_ERR_UNDECLARED_ENTITY,
            xmlErrorLevel::XML_ERR_FATAL as c_int,
            format!(
                "Entity '{}' failed to parse\n",
                String::from_utf8_lossy(&name)
            ),
            Some(name),
            None,
            None,
            0,
            dpos,
        );
    }

    /// UPSTREAM-PARITY (parser.c xmlParseEntityDecl, libxml2 2.9.14): an
    /// external entity's system ID must parse as a URI reference
    /// (xmlParseURI). One that does not is an error, "Invalid URI: <id>",
    /// though not a fatal one (XML erratum E26); one with a fragment is
    /// fatal (XML_ERR_URI_FRAGMENT). Both are raised where
    /// xmlParseExternalID leaves the cursor, after the literal. Returns
    /// whether the system ID is a URI without a fragment: a parameter entity
    /// whose system ID is not one is not declared.
    fn check_entity_system_id(
        &mut self,
        decl_args: &[u8],
        sys: &[u8],
        decl_end_abs: Option<usize>,
    ) -> bool {
        let uri = crate::port::uri::parse_uri(sys);
        if uri.as_ref().is_some_and(|u| u.fragment.is_none()) {
            return true;
        }
        let at = literal_end(decl_args, sys, decl_end_abs);
        let (code, level, msg, str1) = match uri {
            None => (
                XML_ERR_INVALID_URI,
                xmlErrorLevel::XML_ERR_ERROR,
                format!("Invalid URI: {}\n", String::from_utf8_lossy(sys)),
                Some(sys.to_vec()),
            ),
            Some(_) => (
                XML_ERR_URI_FRAGMENT,
                xmlErrorLevel::XML_ERR_FATAL,
                "Fragment not allowed\n".to_string(),
                None,
            ),
        };
        match at {
            Some(pos) => self.raise_error_at(
                XML_FROM_PARSER,
                code,
                level as c_int,
                msg,
                str1,
                None,
                None,
                0,
                pos,
            ),
            None => self.raise_error_now(
                XML_FROM_PARSER,
                code,
                level as c_int,
                msg,
                str1,
                None,
                None,
                0,
            ),
        }
        false
    }

    /// UPSTREAM-PARITY (parser.c xmlParseEntityValue ->
    /// xmlStringDecodeEntities, libxml2 2.9.14): an entity value's character
    /// references are decoded with xmlParseStringCharRef's checks, raised at
    /// `at` (the input stands after the closing quote). The first bad one
    /// ends the decode: `None`, the entity has no value.
    fn decode_entity_value_charrefs(&mut self, v: &[u8], at: Option<usize>) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(v.len());
        let mut i = 0;
        while i < v.len() {
            if v[i] != b'&' || v.get(i + 1) != Some(&b'#') {
                out.push(v[i]);
                i += 1;
                continue;
            }
            let hex = v.get(i + 2) == Some(&b'x');
            let (radix, code, what) = if hex {
                (16, XML_ERR_INVALID_HEX_CHARREF, "hexadecimal")
            } else {
                (10, XML_ERR_INVALID_DEC_CHARREF, "decimal")
            };
            let mut j = i + if hex { 3 } else { 2 };
            let mut val: u32 = 0;
            // `while (cur != ';')`: the end of the value is a NUL, no digit.
            while v.get(j) != Some(&b';') {
                match v.get(j).and_then(|&b| char::from(b).to_digit(radix)) {
                    Some(d) => val = (val * radix + d).min(0x11_0000),
                    None => {
                        self.raise_entity_value_error(
                            code,
                            format!("CharRef: invalid {what} value\n"),
                            0,
                            at,
                        );
                        val = 0;
                        break;
                    }
                }
                j += 1;
            }
            if v.get(j) == Some(&b';') {
                j += 1;
            }
            i = j;
            if val >= 0x11_0000 {
                self.raise_entity_value_error(
                    XML_ERR_INVALID_CHAR,
                    "xmlParseStringCharRef: character reference out of bounds\n".to_string(),
                    0x11_0000,
                    at,
                );
                return None;
            }
            match char::from_u32(val).filter(|_| is_valid_xml_char(val)) {
                Some(ch) => out.extend_from_slice(ch.encode_utf8(&mut [0u8; 4]).as_bytes()),
                None => {
                    self.raise_entity_value_error(
                        XML_ERR_INVALID_CHAR,
                        format!("xmlParseStringCharRef: invalid xmlChar value {val}\n"),
                        c_int::try_from(val).unwrap_or(c_int::MAX),
                        at,
                    );
                    return None;
                }
            }
        }
        Some(out)
    }

    /// A fatal error in an entity value, at `at` (else the current position).
    fn raise_entity_value_error(
        &mut self,
        code: c_int,
        msg: String,
        int1: c_int,
        at: Option<usize>,
    ) {
        let level = xmlErrorLevel::XML_ERR_FATAL as c_int;
        match at {
            Some(pos) => {
                self.raise_error_at(
                    XML_FROM_PARSER,
                    code,
                    level,
                    msg,
                    None,
                    None,
                    None,
                    int1,
                    pos,
                );
            }
            None => self.raise_error_now(XML_FROM_PARSER, code, level, msg, None, None, None, int1),
        }
    }

    /// Parse a `<!ENTITY ...>` declaration (general or parameter).
    ///
    /// # Safety
    ///
    /// - `dtd` must be a valid, non-NULL `_xmlDtd` (passed to
    ///   `entities::add_entity`); `args` is a caller-owned byte slice, live
    ///   for the call; temporary C strings are freed before returning.
    fn parse_entity_decl(&mut self, dtd: *mut _xmlDtd, args: &[u8], decl_end_abs: Option<usize>) {
        let decl_args = args;
        let args = trim_ascii(args);
        // UPSTREAM-PARITY (parser.c xmlParseEntityDecl, 2.9.14): a document's
        // entities are registered by the SAX entityDecl (xmlSAX2EntityDecl),
        // which is not called once a fatal error has disabled SAX; the
        // SAX-compat registry (no document) is filled directly.
        let dtd = if self.is_sax_disabled() && self.registers_through_sax() {
            ptr::null_mut()
        } else {
            dtd
        };
        if args.is_empty() {
            return;
        }
        let mut rest = args;
        let mut is_param = false;
        if rest.starts_with(b"%") {
            is_param = true;
            rest = trim_ascii(&rest[1..]);
        }
        let name_end = rest
            .iter()
            .position(|&b| b.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let name = &rest[..name_end];
        let tail = trim_ascii(&rest[name_end..]);
        if name.is_empty() {
            return;
        }
        let etype = if is_param {
            XML_INTERNAL_PARAMETER_ENTITY as c_int
        } else {
            XML_INTERNAL_GENERAL_ENTITY as c_int
        };
        unsafe {
            let name_cstr = Self::vec_to_cstr_null(name);
            // External: SYSTEM "uri" / PUBLIC "pub" "uri", optionally with an
            // NDATA <notation> suffix (making it an UNPARSED entity).
            if tail.starts_with(b"SYSTEM") || tail.starts_with(b"PUBLIC") {
                let after_kw = trim_ascii(&tail[6..]);
                // UPSTREAM-PARITY (xmlParseEntityDecl): for a SYSTEM-only
                // declaration the first literal is the SystemID; for PUBLIC
                // the first is the public ID and the second the SystemID.
                let (pub_id, sys_id) = if tail.starts_with(b"PUBLIC") {
                    split_two_quoted(after_kw)
                } else {
                    (None, read_quoted(after_kw))
                };
                if let Some(sys) = sys_id {
                    if !self.check_entity_system_id(decl_args, sys, decl_end_abs) && is_param {
                        crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
                        return;
                    }
                }
                // A fatal "Fragment not allowed" just disabled SAX.
                let dtd = if self.is_sax_disabled() && self.registers_through_sax() {
                    ptr::null_mut()
                } else {
                    dtd
                };
                // ndata (only meaningful for general, non-parameter entities):
                // an unparsed entity typed by a notation declaration. The
                // mere presence of NDATA classifies it as unparsed even if no
                // notation name follows (DOMEntity_fields tolerates the empty
                // form and reports an empty notation).
                let (has_ndata, notation) = if !is_param {
                    find_ndata_notation(tail)
                } else {
                    (false, None)
                };
                // UPSTREAM-PARITY (xmlParseEntityDecl / xmlSAX2EntityDecl): a
                // general non-NDATA external entity is PARSED; an NDATA entity
                // is UNPARSED and its notation name is carried on the entity's
                // content so DOMEntity::$notationName resolves it (the SYSTEM
                // id / public id go to SystemID / ExternalID).
                let base_type = if is_param {
                    XML_EXTERNAL_PARAMETER_ENTITY as c_int
                } else {
                    XML_EXTERNAL_GENERAL_PARSED_ENTITY as c_int
                };
                let external_type = if has_ndata && !is_param {
                    crate::libxml2::abi::types::xmlEntityType::XML_EXTERNAL_GENERAL_UNPARSED_ENTITY
                        as c_int
                } else {
                    base_type
                };
                // UPSTREAM-PARITY (parser.c xmlParseExternalID): the quoted
                // literals are stored even when EMPTY (`PUBLIC ""` keeps an
                // allocated empty ExternalID, not NULL).
                let pub_c = pub_id
                    .map(Self::vec_to_cstr_keep_empty)
                    .unwrap_or(ptr::null());
                let sys_c = sys_id
                    .map(Self::vec_to_cstr_keep_empty)
                    .unwrap_or(ptr::null());
                // Only an NDATA (unparsed) entity carries a notation name on its
                // content (present but nameless NDATA keeps an empty string); a
                // parsed external entity has no content of its own.
                let notation_c = if has_ndata && !is_param {
                    Some(
                        notation
                            .as_deref()
                            .map(Self::vec_to_cstr_null)
                            .unwrap_or_else(|| Self::vec_to_cstr_null(b"")),
                    )
                } else {
                    None
                };
                let ent = crate::libxml2::xml::entities::add_entity(
                    dtd,
                    name_cstr,
                    external_type,
                    pub_c,
                    sys_c,
                    notation_c.unwrap_or(ptr::null()),
                );
                // UPSTREAM-PARITY (SAX2.c xmlSAX2EntityDecl): a declared
                // external entity's `URI` is the SystemID resolved against the
                // parser base — the newest input with a filename, else
                // ctxt->directory (which php sets to the CWD for memory
                // loads). xmlNodeGetBase on an ENTITY_DECL node returns
                // ent->URI verbatim (DTDNamedNodeMap: "mypicture.gif"
                // resolves to "<dir>/mypicture.gif").
                if !ent.is_null() && !sys_c.is_null() && (*ent).URI.is_null() {
                    let mut base: *const c_char = ptr::null();
                    let c = &*(*self).ctxt;
                    if let Some(entity_base) = &self.entity_base {
                        // Inside an external DTD or parameter entity:
                        // its own input's filename (NUL-terminated).
                        if let Some(b) = entity_base {
                            base = b.as_ptr() as *const c_char;
                        }
                    } else if !c.inputTab.is_null() {
                        let mut i = c.inputNr - 1;
                        while i >= 0 {
                            let inp = *(c.inputTab.add(i as usize));
                            if !inp.is_null() && !(*inp).filename.is_null() {
                                base = (*inp).filename;
                                break;
                            }
                            if i == 0 {
                                break;
                            }
                            i -= 1;
                        }
                    }
                    if base.is_null() {
                        base = c.directory;
                    }
                    // libxml2 2.9.14's xmlBuildURI, with or without a base:
                    // NULL for a system ID that is no URI reference.
                    (*ent).URI =
                        crate::libxml2::abi::port_bridge::build_uri(sys_c, base.cast::<xmlChar>());
                }
                // UPSTREAM-PARITY (parser.c xmlParseEntityDecl): an NDATA
                // (unparsed) entity fires ONLY `unparsedEntityDecl` — there is
                // no `entityDecl` callback for it (`doctype-notations`).
                if !has_ndata {
                    self.fire_entity_decl(
                        name_cstr,
                        external_type,
                        pub_c,
                        sys_c,
                        ptr::null_mut(),
                        decl_end_abs,
                    );
                }
                if !pub_c.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(pub_c as *mut c_void);
                }
                if !sys_c.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(sys_c as *mut c_void);
                }
                if let Some(n) = notation_c {
                    if !n.is_null() {
                        crate::libxml2::abi::allocator::xmlFreeImpl(n as *mut c_void);
                    }
                }
            } else {
                // Internal: quoted value.
                let value = read_quoted(tail);
                // UPSTREAM-PARITY (parser.c xmlParseEntityValue): the VALUE is
                // decoded for character references (`&#x40;` -> `@`) while the
                // raw literal is kept as the entity's `orig`; general entity
                // references are deliberately NOT expanded here. lxml's
                // `entity.content` reads the decoded value and `entity.orig`
                // the raw one.
                let decoded: Option<Vec<u8>> = match value {
                    Some(v) => {
                        let at = literal_end(decl_args, v, decl_end_abs);
                        self.decode_entity_value_charrefs(v, at)
                    }
                    None => None,
                };
                // A bad character reference was fatal: SAX is disabled
                // (unless recovering) and the document declares nothing.
                if value.is_some()
                    && decoded.is_none()
                    && self.is_sax_disabled()
                    && self.registers_through_sax()
                {
                    crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
                    return;
                }
                let raw = value.map(Self::vec_to_cstr_null).unwrap_or(ptr::null());
                let v = raw;
                let content = decoded
                    .as_ref()
                    .map(|b| Self::vec_to_cstr_null(b.as_slice()))
                    .unwrap_or(ptr::null());
                crate::libxml2::xml::entities::add_entity_with_orig(
                    dtd,
                    name_cstr,
                    etype,
                    ptr::null(),
                    ptr::null(),
                    content,
                    v,
                );
                self.fire_entity_decl(
                    name_cstr,
                    etype,
                    ptr::null(),
                    ptr::null(),
                    content as *mut xmlChar,
                    decl_end_abs,
                );
                if !v.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(v as *mut c_void);
                }
                if !content.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(content as *mut c_void);
                }
            }
            crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
        }
    }

    /// Collect the DTD attribute DEFAULTS of one `<!ATTLIST ...>` body into
    /// the parser-scoped defaults table (upstream `ctxt->attsDefault`, filled
    /// by xmlParseAttributeListDecl): every `attr type default` whose default
    /// declaration carries a value (`#FIXED "v"` or a literal `"v"`).
    /// Mirrors the scan of `parse_attlist_decl` without the DTD writes, and
    /// mirrors upstream's skip of `xmlns`/`xmlns:*` defaults.
    fn collect_attlist_defaults(&mut self, args: &[u8]) {
        let args = trim_ascii(args);
        if args.is_empty() {
            return;
        }
        let name_end = args
            .iter()
            .position(|&b| b.is_ascii_whitespace())
            .unwrap_or(args.len());
        let elem_name = args[..name_end].to_vec();
        if elem_name.is_empty() {
            return;
        }
        let mut rest = trim_ascii(&args[name_end..]);
        let mut defaults: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        let mut types: Vec<(Vec<u8>, c_int)> = Vec::new();
        while !rest.is_empty() {
            let aend = rest
                .iter()
                .position(|&b| b.is_ascii_whitespace())
                .unwrap_or(rest.len());
            let attr_name = &rest[..aend];
            rest = trim_ascii(&rest[aend..]);
            if attr_name.is_empty() {
                break;
            }
            if attr_name == b"xmlns" || attr_name.starts_with(b"xmlns:") {
                // Skip the type + default anyway to keep the scan aligned.
                let consumed = skip_dtd_attr_type(rest);
                rest = trim_ascii(&rest[consumed..]);
                let (_, _, consumed2) = parse_attr_default(rest);
                rest = trim_ascii(&rest[consumed2..]);
                continue;
            }
            let (attr_type, enum_tree, consumed) = parse_attr_type(rest);
            rest = trim_ascii(&rest[consumed..]);
            let (_, default_val, consumed2) = parse_attr_default(rest);
            rest = trim_ascii(&rest[consumed2..]);
            // UPSTREAM-PARITY: this collector only mirrors the scan to
            // record declared types/defaults; the enumeration CHAIN built by
            // parse_attr_type is not attached to any declaration here, so it
            // must be freed (parse_attlist_decl hands its tree to
            // add_attribute_decl; this mirror path dropped it — ASan fuzz
            // leak on enumeration-typed attributes).
            if !enum_tree.is_null() {
                unsafe {
                    crate::libxml2::xml::dtd::free_enumeration(enum_tree);
                }
            }
            // Record the declared type for value normalization (non-CDATA
            // declared types collapse whitespace — c14n inC14N4 NMTOKENS/ID).
            types.push((attr_name.to_vec(), attr_type));
            // UPSTREAM-PARITY (libxml2 2.9.14 parser.c xmlParseStartTag2):
            // the defaults of an element apply in declaration order and an
            // attribute already given is skipped, so the FIRST declaration of
            // an attribute supplies its default.
            let known = defaults.iter().any(|(n, _)| n.as_slice() == attr_name)
                || self.dtd_attr_defaults.iter().any(|(n, d)| {
                    n == &elem_name && d.iter().any(|(a, _)| a.as_slice() == attr_name)
                });
            if let (Some(v), false) = (default_val, known) {
                let mut value = self.decode_attlist_default(v, None, false);
                // UPSTREAM-PARITY (parser.c xmlParseAttributeListDecl): a
                // non-CDATA default is space-normalized before it is stored.
                if attr_type
                    != crate::libxml2::abi::types::xmlAttributeType::XML_ATTRIBUTE_CDATA as c_int
                {
                    value = attr_normalize_space(&value);
                }
                defaults.push((attr_name.to_vec(), value));
            }
        }
        if !types.is_empty() {
            if let Some(e) = self
                .dtd_attr_types
                .iter_mut()
                .find(|(n, _)| n == &elem_name)
            {
                e.1.extend(types);
            } else {
                self.dtd_attr_types.push((elem_name.clone(), types));
            }
        }
        if defaults.is_empty() {
            return;
        }
        if let Some(e) = self
            .dtd_attr_defaults
            .iter_mut()
            .find(|(n, _)| n == &elem_name)
        {
            e.1.extend(defaults);
        } else {
            self.dtd_attr_defaults.push((elem_name, defaults));
        }
    }

    /// Parse a `<!ATTLIST elem attr type default ...>` declaration.
    ///
    /// # Safety
    ///
    /// - `dtd` must be a valid, non-NULL `_xmlDtd`; `args` is a caller-owned
    ///   byte slice live for the call; `elem_decl` (from
    ///   `dtd::get_element_decl_created`) must be NULL or a valid `_xmlElement`
    ///   declaration; the enumeration tree from `parse_attr_type` (if any) is
    ///   handed to `dtd::add_attribute_decl`.
    fn parse_attlist_decl(&mut self, dtd: *mut _xmlDtd, args: &[u8], args_abs: Option<usize>) {
        let origin = args.as_ptr() as usize;
        let args = trim_ascii(args);
        if args.is_empty() {
            return;
        }
        let name_end = args
            .iter()
            .position(|&b| b.is_ascii_whitespace())
            .unwrap_or(args.len());
        let elem_name = &args[..name_end];
        let mut rest = trim_ascii(&args[name_end..]);
        let elem_cstr = Self::vec_to_cstr_null(elem_name);
        unsafe {
            // UPSTREAM-PARITY (parser.c xmlParseAttlistDecl): an ATTLIST for
            // an undeclared element creates an UNDEFINED element declaration
            // (valid.c xmlGetDtdElementDesc). A NULL `dtd` (no registry: a
            // pure-SAX push parse) only means there is nowhere to STORE the
            // declaration — the `attributeDecl` callback still fires.
            if rest.is_empty() {
                // No attribute: 2.9.14's loop never runs, so nothing is
                // declared or created.
                crate::libxml2::abi::allocator::xmlFreeImpl(elem_cstr as *mut c_void);
                return;
            }
            // 2.9.14 xmlAddAttributeDecl creates the attributes table before
            // xmlGetDtdElementDesc2 creates the elements table; each draws
            // from __xmlRandom, so the order is kept.
            if !dtd.is_null() && (*dtd).attributes.is_null() {
                (*dtd).attributes = crate::libxml2::xml::hash::hash_create(0) as *mut c_void;
            }
            let elem_decl = if dtd.is_null() {
                ptr::null_mut()
            } else {
                crate::libxml2::xml::dtd::get_element_decl_created(dtd, elem_cstr)
            };
            if !dtd.is_null() && elem_decl.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(elem_cstr as *mut c_void);
                return;
            }
            while !rest.is_empty() {
                let aend = rest
                    .iter()
                    .position(|&b| b.is_ascii_whitespace())
                    .unwrap_or(rest.len());
                let attr_name = &rest[..aend];
                rest = trim_ascii(&rest[aend..]);
                if attr_name.is_empty() {
                    break;
                }
                // Attribute type.
                let (atype, tree, consumed) = parse_attr_type(rest);
                rest = trim_ascii(&rest[consumed..]);
                // Default declaration.
                let (def, default_val, consumed2) = parse_attr_default(rest);
                rest = trim_ascii(&rest[consumed2..]);
                // Upstream reports from here: past the default and the blanks
                // after it (xmlParseAttributeListDecl's SKIP_BLANKS).
                let at = args_abs.map(|a| a + (rest.as_ptr() as usize - origin));
                // UPSTREAM-PARITY (libxml2 2.9.14 parser.c
                // xmlParseAttributeListDecl): a non-CDATA default is
                // space-normalized (xmlAttrNormalizeSpace) before the SAX
                // event and the defaults table see it.
                let vpos = default_val
                    .zip(args_abs)
                    .map(|(v, a)| a + (v.as_ptr() as usize - origin));
                let default_val = default_val.map(|v| {
                    let d = self.decode_attlist_default(v, vpos, true);
                    if atype
                        == crate::libxml2::abi::types::xmlAttributeType::XML_ATTRIBUTE_CDATA
                            as c_int
                    {
                        d
                    } else {
                        attr_normalize_space(&d)
                    }
                });
                // UPSTREAM-PARITY (SAX2.c xmlSAX2AttributeDecl): the
                // declaration is keyed by the attribute's LOCAL name plus its
                // PREFIX (valid.c xmlAddAttributeDecl: xmlHashAdd3(name, ns,
                // elem) with ns = prefix). The raw QName is split here so
                // `<!ATTLIST root p:A ...>` is looked up as ("A", "p",
                // "root") — xmlGetDtdQAttrDesc / xmlHasNsProp rely on that.
                let (local_cstr, prefix_cstr) = match attr_name.iter().position(|&b| b == b':') {
                    Some(c) if c > 0 && c + 1 < attr_name.len() => (
                        Self::vec_to_cstr_null(&attr_name[c + 1..]),
                        Self::vec_to_cstr_null(&attr_name[..c]),
                    ),
                    _ => (Self::vec_to_cstr_null(attr_name), ptr::null()),
                };
                let dv = default_val
                    .as_ref()
                    .map(|s| Self::vec_to_cstr_null(s))
                    .unwrap_or(ptr::null());
                // UPSTREAM-PARITY (parser.c xmlParseAttributeListDecl): the
                // `attributeDecl` callback fires for EVERY attribute of the
                // declaration, before the declaration is stored, and carries
                // the raw QName plus the enumeration tree. The probe compares
                // it line-for-line (`doctype-attr-default` declares three
                // attributes in one ATTLIST).
                let delivered = self.fire_sax_attribute_decl(
                    elem_name,
                    attr_name,
                    atype,
                    def,
                    default_val.as_deref(),
                    tree,
                );
                if dtd.is_null() && !delivered && !tree.is_null() {
                    // Nowhere to store it and nobody to hand it to.
                    crate::libxml2::xml::dtd::free_enumeration(tree);
                }
                let mut dv = dv;
                if !dtd.is_null()
                    && attr_name == b"xml:id"
                    && atype
                        != crate::libxml2::abi::types::xmlAttributeType::XML_ATTRIBUTE_ID as c_int
                {
                    // UPSTREAM-PARITY (libxml2 2.9.14 SAX2.c
                    // xmlSAX2AttributeDecl): reported, the validity flag kept.
                    let valid = (*self.ctxt).valid;
                    self.raise_attlist_valid(
                        crate::libxml2::abi::types::XML_FROM_DTD,
                        540,
                        crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_ERROR as c_int,
                        "xml:id : attribute type should be ID\n".to_owned(),
                        at,
                    );
                    (*self.ctxt).valid = valid;
                }
                if !dtd.is_null() {
                    // UPSTREAM-PARITY (libxml2 2.9.14 valid.c
                    // xmlAddAttributeDecl): a default the type rejects is
                    // reported (element name first, as the C format has it)
                    // and the declaration keeps no default; the parser's
                    // defaults table still holds it.
                    let checked = default_val.as_ref().map(|d| {
                        let mut z = d.clone();
                        z.push(0);
                        crate::libxml2::xml::validation::validate_attribute_value(atype, z.as_ptr())
                    });
                    if checked == Some(0) {
                        (*self.ctxt).valid = 0;
                        self.raise_attlist_valid(
                            crate::libxml2::abi::types::XML_FROM_VALID,
                            500,
                            crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_ERROR as c_int,
                            format!(
                                "Attribute {} of {}: invalid default value\n",
                                String::from_utf8_lossy(elem_name),
                                crate::libxml2::xml::string::xmlstr_to_string(local_cstr),
                            ),
                            at,
                        );
                        if !dv.is_null() {
                            crate::libxml2::abi::allocator::xmlFreeImpl(dv as *mut c_void);
                        }
                        dv = ptr::null();
                    }
                    // UPSTREAM-PARITY (valid.c xmlAddAttributeDecl): a second
                    // declaration of the attribute is a warning and is
                    // dropped.
                    let table = (*dtd).attributes as *mut crate::libxml2::xml::hash::HashTable;
                    let elem_key = if elem_decl.is_null() {
                        ptr::null()
                    } else {
                        (*elem_decl).name
                    };
                    let redefined = !table.is_null()
                        && !crate::libxml2::xml::hash::hash_lookup3(
                            table,
                            local_cstr,
                            prefix_cstr,
                            elem_key,
                        )
                        .is_null();
                    if !redefined
                        && atype
                            == crate::libxml2::abi::types::xmlAttributeType::XML_ATTRIBUTE_ID
                                as c_int
                        && !elem_decl.is_null()
                    {
                        // UPSTREAM-PARITY (valid.c xmlAddAttributeDecl,
                        // xmlScanIDAttributeDecl): a second ID attribute of
                        // the element; "too may" is C's spelling.
                        let mut a = (*elem_decl).attributes;
                        let mut has_id = false;
                        while !a.is_null() {
                            if (*a).atype
                                == crate::libxml2::abi::types::xmlAttributeType::XML_ATTRIBUTE_ID
                                    as c_int
                            {
                                has_id = true;
                                break;
                            }
                            a = (*a).nexth;
                        }
                        if has_id {
                            (*self.ctxt).valid = 0;
                            self.raise_attlist_valid(
                                crate::libxml2::abi::types::XML_FROM_VALID,
                                520,
                                crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_ERROR as c_int,
                                format!(
                                    "Element {} has too may ID attributes defined : {}\n",
                                    String::from_utf8_lossy(elem_name),
                                    crate::libxml2::xml::string::xmlstr_to_string(local_cstr),
                                ),
                                at,
                            );
                        }
                    }
                    if redefined {
                        self.raise_attlist_valid(
                            crate::libxml2::abi::types::XML_FROM_VALID,
                            501,
                            crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_WARNING as c_int,
                            format!(
                                "Attribute {} of element {}: already defined\n",
                                crate::libxml2::xml::string::xmlstr_to_string(local_cstr),
                                String::from_utf8_lossy(elem_name),
                            ),
                            at,
                        );
                    }
                }
                crate::libxml2::xml::dtd::add_attribute_decl(
                    dtd,
                    elem_decl,
                    local_cstr,
                    prefix_cstr,
                    atype,
                    def,
                    dv,
                    tree,
                );
                if self.sax2_mode() {
                    self.record_attlist_attr(
                        elem_name,
                        attr_name,
                        atype,
                        def,
                        default_val.is_some(),
                    );
                }
                if !dv.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(dv as *mut c_void);
                }
                if !prefix_cstr.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(prefix_cstr as *mut c_void);
                }
                crate::libxml2::abi::allocator::xmlFreeImpl(local_cstr as *mut c_void);
            }
            crate::libxml2::abi::allocator::xmlFreeImpl(elem_cstr as *mut c_void);
        }
    }

    /// 2.9.14 `xmlAddDefAttrs` and `xmlAddSpecialAttrs` for one attribute of
    /// an `<!ATTLIST ...>` declaration, as far as their tables go.
    ///
    /// `ctxt->attsDefault` is created by the first default kept: one that is
    /// neither `#IMPLIED` nor `#REQUIRED`, of an attribute not declared
    /// before. `ctxt->attsSpecial` is created by the first attribute and
    /// records each `(element, attribute)` with its type, which is how a
    /// redeclaration is told. Both creations are `xmlHashCreateDict(10)`,
    /// drawing from `__xmlRandom`; the defaults themselves are kept in
    /// `dtd_attr_defaults`.
    ///
    /// # Safety
    ///
    /// `self.ctxt` must be a valid parser context.
    unsafe fn record_attlist_attr(
        &mut self,
        elem: &[u8],
        attr: &[u8],
        atype: c_int,
        def: c_int,
        has_default: bool,
    ) {
        use crate::libxml2::abi::types::xmlAttributeDefault;
        use crate::libxml2::xml::hash;
        let mut e = elem.to_vec();
        e.push(0);
        let mut a = attr.to_vec();
        a.push(0);
        unsafe {
            let ctxt = self.ctxt;
            let special = (*ctxt).attsSpecial as *mut hash::HashTable;
            let declared = !special.is_null()
                && !hash::hash_lookup2(special, e.as_ptr(), a.as_ptr()).is_null();
            if has_default
                && def != xmlAttributeDefault::XML_ATTRIBUTE_IMPLIED as c_int
                && def != xmlAttributeDefault::XML_ATTRIBUTE_REQUIRED as c_int
                && !declared
                && (*ctxt).attsDefault.is_null()
            {
                (*ctxt).attsDefault = hash::hash_create(10) as *mut c_void;
            }
            if (*ctxt).attsSpecial.is_null() {
                (*ctxt).attsSpecial = hash::hash_create(10) as *mut c_void;
            }
            if !declared {
                // `(void *) (ptrdiff_t) type`: attribute types start at 1.
                hash::hash_add_entry2(
                    (*ctxt).attsSpecial as *mut hash::HashTable,
                    e.as_ptr(),
                    a.as_ptr(),
                    atype as usize as *mut c_void,
                );
            }
        }
    }

    /// Fire the SAX `attributeDecl` callback for one attribute of an
    /// `<!ATTLIST ...>` declaration (upstream `xmlParseAttributeListDecl`).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with a valid
    ///   `sax`/`userData`; `tree` may be NULL or an enumeration tree owned by
    ///   the DTD caller (the callback only reads it).
    #[allow(clippy::too_many_arguments)]
    fn fire_sax_attribute_decl(
        &self,
        elem: &[u8],
        fullname: &[u8],
        atype: c_int,
        def: c_int,
        default_val: Option<&[u8]>,
        tree: *mut crate::libxml2::abi::structs::_xmlEnumeration,
    ) -> bool {
        if self.sax_blocked() || self.below_delivery_boundary() {
            return false;
        }
        unsafe {
            let sax = &*(*self.ctxt).sax;
            if sax.attributeDecl.is_none() {
                return false;
            }
            let ctx = (*self.ctxt).userData;
            let elem_c = Self::vec_to_cstr_null(elem);
            let full_c = Self::vec_to_cstr_null(fullname);
            let dv_c = default_val
                .map(Self::vec_to_cstr_null)
                .unwrap_or(ptr::null());
            SaxDispatcher::attribute_decl(sax, ctx, elem_c, full_c, atype, def, dv_c, tree);
            crate::libxml2::abi::allocator::xmlFreeImpl(elem_c as *mut c_void);
            crate::libxml2::abi::allocator::xmlFreeImpl(full_c as *mut c_void);
            if !dv_c.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(dv_c as *mut c_void);
            }
            true
        }
    }

    /// Parse a `<!NOTATION ...>` declaration.
    ///
    /// # Safety
    ///
    /// - `dtd` must be a valid, non-NULL `_xmlDtd`; `args` is a caller-owned
    ///   byte slice live for the call; temporary C strings are freed before
    ///   returning.
    fn parse_notation_decl(dtd: *mut _xmlDtd, args: &[u8]) {
        let args = trim_ascii(args);
        if args.is_empty() {
            return;
        }
        let name_end = args
            .iter()
            .position(|&b| b.is_ascii_whitespace())
            .unwrap_or(args.len());
        let name = &args[..name_end];
        let tail = trim_ascii(&args[name_end..]);
        let name_cstr = Self::vec_to_cstr_null(name);
        unsafe {
            // UPSTREAM-PARITY (parser.c xmlParseNotationDecl): `PUBLIC "pub"
            // "sys"` puts the public id in ExternalID and the URI in
            // SystemID; `SYSTEM "sys"` leaves ExternalID absent and stores
            // the URI in SystemID only (php DOMNotation::$publicId reads
            // ExternalID and maps NULL to "").
            let (pub_id, sys_id) = if tail.len() >= 6 && tail[..6].eq_ignore_ascii_case(b"PUBLIC") {
                split_two_quoted(trim_ascii(&tail[6..]))
            } else if tail.len() >= 6 && tail[..6].eq_ignore_ascii_case(b"SYSTEM") {
                (None, read_quoted(trim_ascii(&tail[6..])))
            } else {
                split_two_quoted(tail)
            };
            let pub_c = pub_id.map(Self::vec_to_cstr_null).unwrap_or(ptr::null());
            let sys_c = sys_id.map(Self::vec_to_cstr_null).unwrap_or(ptr::null());
            crate::libxml2::xml::dtd::add_notation_decl(dtd, name_cstr, pub_c, sys_c);
            if !pub_c.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(pub_c as *mut c_void);
            }
            if !sys_c.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(sys_c as *mut c_void);
            }
            crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
        }
    }

    /// Parse the external DTD subset.
    ///
    /// When XML_PARSE_DTDLOAD is set upstream resolves and parses the
    /// referenced external DTD, merging its declarations into the document's
    /// external subset (`doc->extSubset`). The candidate mirrors this for the
    /// common file case: resolve `sys_id` relative to the document URL's
    /// directory, read the file, and parse its declarations into the DTD node.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with a
    ///   valid `sax` handler and matching `userData`; the SAX event receives
    ///   NUL-terminated strings that are intentionally leaked, remaining
    ///   valid until the process exits.
    fn parse_external_subset(
        &mut self,
        name: &[u8],
        ext_id: Option<&[u8]>,
        sys_id: Option<&[u8]>,
    ) -> Result<(), ()> {
        // Create the external subset DTD node (upstream xmlParserLoadSubset
        // -> xmlNewDtd), which becomes doc->extSubset. nokogiri reads it back
        // as Document#external_subset.
        let name_cstr = Self::vec_to_cstr_null(name);
        let ext_cstr = ext_id.map(Self::vec_to_cstr_null).unwrap_or(ptr::null());
        let sys_cstr = sys_id.map(Self::vec_to_cstr_null).unwrap_or(ptr::null());
        let dtd = unsafe {
            crate::libxml2::abi::exports_xml2::xmlNewDtd(
                (*self.ctxt).myDoc,
                name_cstr as *const xmlChar,
                ext_cstr as *const xmlChar,
                sys_cstr as *const xmlChar,
            )
        };
        if !dtd.is_null() {
            unsafe {
                (*self.ctxt).inSubset = 1;
            }
            if let Some(sys) = sys_id {
                self.load_external_dtd_file(dtd, ext_id, sys);
            }
            unsafe {
                (*self.ctxt).inSubset = 0;
            }
        }

        // Fire externalSubset SAX event
        if !self.is_sax_disabled() {
            unsafe {
                let sax = &*(*self.ctxt).sax;
                let ctx = (*self.ctxt).userData;
                SaxDispatcher::external_subset(sax, ctx, name_cstr, ext_cstr, sys_cstr);
            }
        }

        if !name_cstr.is_null() {
            unsafe { crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void) };
        }
        if !ext_cstr.is_null() {
            unsafe { crate::libxml2::abi::allocator::xmlFreeImpl(ext_cstr as *mut c_void) };
        }
        if !sys_cstr.is_null() {
            unsafe { crate::libxml2::abi::allocator::xmlFreeImpl(sys_cstr as *mut c_void) };
        }

        Ok(())
    }

    /// Resolve a DTD system ID, read its declarations, and parse them into
    /// `dtd`.
    ///
    /// # UPSTREAM-PARITY (parser.c xmlParseExternalSubset ->
    /// xmlCtxtParseExternalEntity -> xmlNewInputFromUrl)
    ///
    /// The external subset is fetched through the registered external entity
    /// loader (`xmlLoadExternalEntity`), which is how a consumer's resolver
    /// (lxml's `xmlSetExternalEntityLoader` document loader, php's streams
    /// loader) supplies the DTD. Only when no loader yields an input does the
    /// built-in filesystem path apply.
    fn load_external_dtd_file(&mut self, dtd: *mut _xmlDtd, ext_id: Option<&[u8]>, sys_id: &[u8]) {
        // UPSTREAM-PARITY (SAX2.c xmlSAX2ExternalSubset, libxml2 2.9.14): the
        // subset's input keeps the filename the loader gave it, else
        // `xmlCanonicPath(SystemID)`; entities declared in it resolve their
        // system IDs against that.
        let (content, filename) = match self.load_external_dtd_through_loader(ext_id, sys_id) {
            Some(loaded) => loaded,
            None => match self.resolve_dtd_path(sys_id) {
                Some(p) => match std::fs::read(&p) {
                    Ok(bytes) => (bytes, None),
                    Err(_) => return,
                },
                None => return,
            },
        };
        if content.is_empty() {
            return;
        }
        let mut base = filename.unwrap_or_else(|| sys_id.to_vec());
        base.push(0);
        let outer_base = self.entity_base.replace(Some(base));
        // Parse declarations from the external file (same grammar as the
        // internal subset, but the file root has no <!DOCTYPE> wrapper). The
        // shared fragment processor handles markup declarations, comments,
        // PIs, inline parameter-entity references and decl-level PE refs
        // (nested external PEs included).
        let mut dtd_opt = Some(dtd);
        let _ = self.process_dtd_fragment(&mut dtd_opt, &content, 0, true, None);
        self.entity_base = outer_base;
    }

    /// Fetch an external DTD system id through the consumer's entity machinery,
    /// returning its bytes (None when nothing supplied an input).
    ///
    /// # UPSTREAM-PARITY (SAX2.c xmlSAX2ExternalSubset ->
    /// xmlSAX2ResolveEntity -> xmlLoadExternalEntity)
    ///
    /// The system id is first resolved into an absolute URI against the
    /// document's base URL, then handed to the SAX `resolveEntity` callback
    /// when one is installed (the default handler builds the URI and calls the
    /// registered external entity loader), else straight to
    /// `xmlLoadExternalEntity`.
    fn load_external_dtd_through_loader(
        &self,
        ext_id: Option<&[u8]>,
        sys_id: &[u8],
    ) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
        // Absolute URI: xmlBuildURI(systemId, base) with the document input's
        // filename (or the parser directory) as base, like xmlSAX2ResolveEntity.
        let mut sys = sys_id.to_vec();
        sys.push(0);
        let base: *const c_char = unsafe {
            let input = (*self.ctxt).input;
            let mut b: *const c_char = ptr::null();
            if !input.is_null() && !(*input).filename.is_null() {
                b = (*input).filename;
            }
            if b.is_null() {
                b = (*self.ctxt).directory;
            }
            b
        };
        let uri_ptr = unsafe {
            crate::libxml2::abi::exports_uri::xmlBuildURI(sys.as_ptr() as *const c_char, base)
        };
        // xmlBuildURI(NULL base) copies the URI; a NULL result falls back to the
        // raw system id.
        let uri_owned: Option<Vec<u8>> = if uri_ptr.is_null() {
            None
        } else {
            let bytes = unsafe {
                core::slice::from_raw_parts(
                    uri_ptr as *const u8,
                    libc::strlen(uri_ptr as *const c_char),
                )
                .to_vec()
            };
            unsafe { crate::libxml2::abi::allocator::xmlFreeImpl(uri_ptr as *mut c_void) };
            Some(bytes)
        };
        let mut uri = uri_owned.clone().unwrap_or_else(|| sys_id.to_vec());
        uri.push(0);
        let mut public = ext_id.map(|e| e.to_vec()).unwrap_or_default();
        if !public.is_empty() {
            public.push(0);
        }
        let public_ptr = if public.is_empty() {
            ptr::null()
        } else {
            public.as_ptr() as *const c_char
        };

        let loaded = unsafe {
            let sax = (*self.ctxt).sax;
            let mut input = ptr::null_mut();
            if !sax.is_null() {
                if let Some(resolve) = (*sax).resolveEntity {
                    input = resolve(
                        (*self.ctxt).userData,
                        public_ptr as *const xmlChar,
                        uri.as_ptr() as *const xmlChar,
                    );
                }
            }
            if input.is_null() {
                input = crate::libxml2::abi::exports_parser::xmlLoadExternalEntity(
                    uri.as_ptr() as *const c_char,
                    public_ptr,
                    self.ctxt,
                );
            }
            input
        };
        if loaded.is_null() {
            return None;
        }
        let loaded_input = unsafe { Self::take_loaded_input(loaded) };
        Some(loaded_input)
    }

    /// The bytes of an input an entity loader returned (read through its
    /// buffer's callback when the bytes are still behind it), and its
    /// filename; frees the input.
    ///
    /// # Safety
    ///
    /// `loaded` is a valid input from `xmlLoadExternalEntity` or a
    /// `resolveEntity` callback, not yet freed.
    unsafe fn take_loaded_input(loaded: *mut _xmlParserInput) -> (Vec<u8>, Option<Vec<u8>>) {
        unsafe {
            let bytes = crate::libxml2::abi::exports_parser::parser_input_contents(loaded);
            let filename = if (*loaded).filename.is_null() {
                None
            } else {
                Some(
                    std::ffi::CStr::from_ptr((*loaded).filename)
                        .to_bytes()
                        .to_vec(),
                )
            };
            crate::libxml2::abi::exports_xml2::xmlFreeInputStream(loaded);
            (bytes, filename)
        }
    }

    /// Resolve a DTD system id to a filesystem path, honoring a relative
    /// reference against the document URL's directory.
    fn resolve_dtd_path(&self, sys_id: &[u8]) -> Option<std::path::PathBuf> {
        let sys = core::str::from_utf8(sys_id).ok()?;
        // UPSTREAM-PARITY: a file:/// system id (php rawurlencode'd absolute
        // DTD paths, e.g. "file:///%2Fsrcb%2F...%2Fdtdexample.dtd") resolves
        // to the percent-decoded local path; non-file URIs have no local
        // resolution.
        if let Some(rest) = sys.strip_prefix("file://") {
            // "file:///abs/path": the path is the whole remainder;
            // "file://host/abs/path": drop the authority component.
            let path_enc = if rest.starts_with('/') {
                rest
            } else {
                match rest.splitn(2, '/').nth(1) {
                    Some(p) => p,
                    None => rest,
                }
            };
            let decoded = percent_decode_uri(path_enc);
            return Some(std::path::PathBuf::from(decoded));
        }
        if sys.contains("://") {
            // Non-file URI (http etc.): no local resolution.
            return None;
        }
        let doc_url = unsafe { (*self.ctxt).myDoc };
        let mut dir: Option<std::path::PathBuf> = None;
        if !doc_url.is_null() {
            let url = unsafe { (*doc_url).URL };
            if !url.is_null() {
                let url_str = unsafe { std::ffi::CStr::from_ptr(url as *const c_char) }
                    .to_str()
                    .ok();
                dir = url_str.and_then(|u| {
                    let p = std::path::Path::new(u);
                    p.parent().map(|d| d.to_path_buf())
                });
            }
        }
        // UPSTREAM-PARITY: memory loads resolve relative ids against the
        // parser's base directory (`ctxt->directory`, set by php for
        // DOMDocument::loadXML from the CWD) — the document URL is only
        // assigned after the parse, so it cannot serve as a base here.
        if dir.is_none() {
            let d = unsafe { (*self.ctxt).directory };
            if !d.is_null() {
                let ds = unsafe { std::ffi::CStr::from_ptr(d as *const c_char) }
                    .to_str()
                    .ok()
                    .map(|s| s.to_string());
                dir = ds.map(std::path::PathBuf::from);
            }
        }
        let sys_path = std::path::Path::new(sys);
        if sys_path.is_absolute() {
            Some(sys_path.to_path_buf())
        } else if let Some(d) = dir {
            Some(d.join(sys_path))
        } else {
            Some(sys_path.to_path_buf())
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Content parsing
    // ─────────────────────────────────────────────────────────────────────────

    /// Parse the root element (upstream `xmlParseDocument` element branch):
    /// the root start tag was pushed back by the prolog. After the root,
    /// trailing misc (comments/PIs/whitespace) is consumed and any
    /// remaining input raises "Extra content at the end of the document"
    /// (upstream `xmlParserCheckEOF` with XML_ERR_DOCUMENT_END).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; the
    ///   `disableSAX` and `errNo` fields are read.
    fn parse_content(&mut self) -> Result<(), ()> {
        // The root start tag is read from the prolog, outside content.
        self.tokenizer.set_in_content(false);
        let token = self.tokenizer.next_token_raw();
        self.raise_pending_errors();
        match token {
            XmlToken::StartTag {
                name,
                attributes,
                attr_end,
                attr_start,
                end_pos,
                empty,
                unterminated,
            } => {
                if unterminated {
                    // Errors (incl. "Couldn't find end of Start Tag") were
                    // already raised; upstream's element parse failed. The
                    // construct may continue on a later push call, so an
                    // incremental probe (or eager-partial delivery) must not
                    // deliver.
                    if self.probe || self.partial_delivery {
                        self.set_truncated();
                        return Err(());
                    }
                    // UPSTREAM-PARITY (parser.c xmlParseDocument, libxml2
                    // 2.9.14): a failed root element still goes on to the
                    // trailing Misc and the "Extra content" check below.
                    if !self.pull_document {
                        return Err(());
                    }
                } else {
                    self.parse_element(name, attributes, attr_end, attr_start, end_pos, empty)?;
                }

                // UPSTREAM-PARITY: a catastrophic stop (disableSAX == 2)
                // ends the parse without the trailing checks.
                if unsafe { (*self.ctxt).disableSAX } == 2 {
                    return Ok(());
                }

                // UPSTREAM-PARITY: trailing misc, then xmlParserCheckEOF.
                self.parse_misc_after_root()?;
                if !self.tokenizer.input().current_ref().remaining().is_empty() {
                    // UPSTREAM-PARITY (parser.c xmlParseDocument, libxml2
                    // 2.9.14): raised after earlier errors too in a pull
                    // parse (see `pull_document`).
                    if self.pull_document
                        || unsafe { (*self.ctxt).errNo } == crate::libxml2::abi::types::XML_ERR_OK
                    {
                        self.raise_error_now(
                            XML_FROM_PARSER,
                            XML_ERR_DOCUMENT_END,
                            xmlErrorLevel::XML_ERR_FATAL as c_int,
                            "Extra content at the end of the document\n".to_string(),
                            None,
                            None,
                            None,
                            0,
                        );
                        return Err(());
                    }
                }
                Ok(())
            }
            _ => Err(()),
        }
    }

    /// Consume trailing misc after the root element (upstream
    /// `xmlParseMisc`): blanks, PIs, comments. Anything else (including a
    /// second root or stray text) raises "Extra content at the end of the
    /// document" at the token start (upstream `xmlParserCheckEOF`).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; the
    ///   `errNo` field is read to gate the "Extra content" error.
    fn parse_misc_after_root(&mut self) -> Result<(), ()> {
        // Stray text after the root is not decoded (xmlParseMisc).
        self.tokenizer.set_in_content(false);
        loop {
            let (token, start) = self.tokenizer.next_token_with_start();
            self.raise_pending_errors();
            match token {
                XmlToken::Eof => return Ok(()),
                XmlToken::Comment { data, unterminated } => {
                    if unterminated && (self.probe || self.partial_delivery) {
                        // See parse_prolog's Comment arm (SP-14.3.1-8).
                        self.set_truncated();
                        return Err(());
                    }
                    self.sax_comment(&data);
                }
                XmlToken::ProcessingInstruction {
                    target,
                    data,
                    unterminated,
                    ..
                } => {
                    // See parse_prolog's PI arm (KEY-3): pause in probes.
                    if unterminated && (self.probe || self.partial_delivery) {
                        self.set_truncated();
                        return Err(());
                    }
                    self.sax_pi(&target, &data);
                }
                XmlToken::Characters(text) => {
                    if !self.text_is_whitespace_only(&text) {
                        // UPSTREAM-PARITY (parser.c xmlParseDocument,
                        // libxml2 2.9.14): whatever follows the trailing
                        // misc raises the fatal "Extra content", after
                        // earlier errors too (2.12+ skips it once errNo is
                        // set; DOMDocument_load_error2_pre2_11 expects it
                        // after a tag mismatch). Other parses keep the
                        // 2.12 errNo gate (see `pull_document`).
                        if self.pull_document
                            || unsafe { (*self.ctxt).errNo }
                                == crate::libxml2::abi::types::XML_ERR_OK
                        {
                            self.raise_error_at(
                                XML_FROM_PARSER,
                                XML_ERR_DOCUMENT_END,
                                xmlErrorLevel::XML_ERR_FATAL as c_int,
                                "Extra content at the end of the document\n".to_string(),
                                None,
                                None,
                                None,
                                0,
                                start,
                            );
                            return Err(());
                        }
                        return Ok(());
                    }
                }
                _ => {
                    // UPSTREAM-PARITY: as above.
                    if self.pull_document
                        || unsafe { (*self.ctxt).errNo } == crate::libxml2::abi::types::XML_ERR_OK
                    {
                        self.raise_error_at(
                            XML_FROM_PARSER,
                            XML_ERR_DOCUMENT_END,
                            xmlErrorLevel::XML_ERR_FATAL as c_int,
                            "Extra content at the end of the document\n".to_string(),
                            None,
                            None,
                            None,
                            0,
                            start,
                        );
                        return Err(());
                    }
                    return Ok(());
                }
            }
        }
    }

    /// Run the element-close sequence for `open`: the end-element SAX event
    /// (the default SAX handler pops nodeTab/nodeNr internally), the pop of
    /// the element's own namespace declarations from the parser-scoped stack,
    /// and the pop of the element name (upstream xmlParseElementEnd).
    pub(crate) fn close_open_element(&mut self, open: &OpenElement) {
        self.sax_end_element(&open.name);
        self.ns_scope.truncate(open.ns_scope_mark);
        self.pop_name();
    }

    /// Close the CURRENT element and resume its parent's content loop.
    /// Returns `true` when the element that closed was the ROOT of this
    /// parse_element call (the subtree parse is complete and the caller
    /// should return Ok); `false` when a parent frame was resumed.
    fn close_element_and_resume(
        &mut self,
        cur: &mut OpenElement,
        stack: &mut Vec<OpenElement>,
    ) -> bool {
        self.close_open_element(cur);
        match stack.pop() {
            Some(parent) => {
                *cur = parent;
                false
            }
            None => true,
        }
    }

    /// Parse one element: its start tag, content, and end.
    ///
    /// # Iterative element driver (R-000199)
    ///
    /// This is the engine's element-content descent. Upstream xmlParseChunk
    /// drives the identical work through the ITERATIVE xmlParseTryOrFinish
    /// state machine (no per-element C recursion), so the oracle parses
    /// depth-20000 documents on a 1MB stack. The candidate used to recurse
    /// `parse_element -> parse_element_content -> parse_element` per nesting
    /// level (~3.3KB/level at the -O0 dev profile: depth 4000 SEGFAULTed on
    /// the 8MB php stack where the oracle parses 20000+).
    ///
    /// The content loop below therefore processes ONE element at a time with
    /// an EXPLICIT heap stack of open-element frames: a nested start tag
    /// pushes the current element and switches to the child (no C-stack
    /// growth), and an end tag closes the current element and resumes the
    /// parent's loop. Every branch is a verbatim continuation of the old
    /// `parse_element_content` body — the SAX/name/namespace push/pop order
    /// (and each error path's pop behavior) is unchanged, so observable
    /// behavior is identical at every depth.
    fn parse_element(
        &mut self,
        name: Vec<u8>,
        attributes: Vec<(Vec<u8>, Vec<u8>)>,
        attr_end: Vec<usize>,
        attr_start: Vec<usize>,
        end_pos: usize,
        empty: bool,
    ) -> Result<(), ()> {
        let open =
            self.parse_element_start(name, attributes, attr_end, attr_start, end_pos, empty)?;
        self.parse_element_from_open(open)
    }

    /// Drive one already-opened element to its matching end tag: the content
    /// loop plus the close sequence (upstream `xmlParseContentInternal` entered
    /// from `xmlParseElement`). Split out of [`Self::parse_element`] so the
    /// entity-content sub-parse ([`Self::parse_entity_content_sax`]) can reuse
    /// the SAME loop for a nested element instead of growing a second one.
    fn parse_element_from_open(&mut self, open: OpenElement) -> Result<(), ()> {
        if open.empty {
            self.close_open_element(&open);
            return Ok(());
        }

        // Explicit open-element frames (the former C-stack recursion levels).
        // Each frame is an OpenElement whose `empty` is false (only non-empty
        // elements are pushed).
        let mut stack: Vec<OpenElement> = Vec::new();
        let mut cur = open;
        loop {
            // UPSTREAM-PARITY: catastrophic errors (RESOURCE_LIMIT /
            // ENTITY_LOOP) set disableSAX = 2, which really stops the
            // parser. Each open level breaks its own content loop in turn
            // (the recursive version did the same at its loop top), closing
            // its element, until the stack empties.
            if unsafe { (*self.ctxt).disableSAX } == 2 {
                if self.close_element_and_resume(&mut cur, &mut stack) {
                    return Ok(());
                }
                continue;
            }
            if self.element_depth_exceeded() {
                continue;
            }
            // libxml2 2.9.14 decodes text only in xmlParseContent.
            self.tokenizer.set_in_content(true);
            let next = self.tokenizer.next_token_raw();
            self.raise_pending_errors();
            match next {
                XmlToken::EndTag {
                    name: end_name,
                    unterminated,
                    ..
                } => {
                    // An end tag cut off by the end of the currently
                    // available input (chunk boundary): in an incremental
                    // probe (or eager-partial delivery) this pauses — the
                    // tag may complete on a later push call — and never
                    // delivers (SP-14.3.1-3). On a REAL terminating parse
                    // the truncation is final: upstream xmlParseEndTag2
                    // first reports the missing '>' (XML_ERR_GT_REQUIRED
                    // 73, "expected '>'") and only then runs its
                    // name-mismatch check (the oracle's terminating call
                    // for `<doc></do` raises both, errNo ending at 76).
                    if unterminated && (self.probe || self.partial_delivery) {
                        self.set_truncated();
                        return Err(());
                    }
                    if unterminated {
                        self.raise_error_now(
                            XML_FROM_PARSER,
                            crate::libxml2::abi::types::XML_ERR_GT_REQUIRED,
                            xmlErrorLevel::XML_ERR_FATAL as c_int,
                            "expected '>'\n".to_string(),
                            None,
                            None,
                            None,
                            0,
                        );
                    }
                    // Check for matching end tag. When the end tag names
                    // a DIFFERENT element, upstream xmlParseElementEnd /
                    // xmlParseEndTag2 (2.15) does not stop the parse: it
                    // reports XML_ERR_TAG_NAME_MISMATCH (76, FATAL) and
                    // closes the CURRENT open element as if its own end
                    // tag had appeared (the stray name only feeds the
                    // message), then keeps scanning — subsequent
                    // structural errors are reported too
                    // (DOMDocument_loadXML_error1_gte2_12 reports a
                    // second mismatch later in the document). Closing the
                    // current element is recovery-independent: the error
                    // clears wellFormed, which decides whether the doc is
                    // kept, not whether scanning continues.
                    if end_name.as_slice() != cur.name.as_slice() {
                        // UPSTREAM-PARITY (xmlParseEndTag2 vs xmlParseEndTag1):
                        // XML_ERR_TAG_NAME_MISMATCH (76), FATAL, str1 = open
                        // name, str2 = close name, int1 = open line. The SAX2
                        // scanner receives the open tag and reports
                        // `tag->line`; the SAX1 scanner is called as
                        // `xmlParseEndTag1(ctxt, 0)` — a LITERAL zero (the
                        // push arm and `xmlParseElementEnd` agree).
                        //
                        // Upstream consumes the end
                        // tag's `>` (NEXT1) BEFORE this raise, so
                        // ctxt->input sits on the end tag's own line
                        // when the generic error handler fires — PHP
                        // prints ctxt->input->line, so the mirror must
                        // be refreshed first (a broken start tag can
                        // leave the tokenizer scanning silently across
                        // many lines with no SAX event in between,
                        // DOMDocument_loadXML_error2_gte2_12's line 7).
                        self.sync_input_position();
                        let line = if self.sax2_mode() { cur.open_line } else { 0 };
                        self.raise_error_now(
                            XML_FROM_PARSER,
                            XML_ERR_TAG_NAME_MISMATCH,
                            xmlErrorLevel::XML_ERR_FATAL as c_int,
                            format!(
                                "Opening and ending tag mismatch: {} line {} and {}\n",
                                String::from_utf8_lossy(&cur.name),
                                line,
                                String::from_utf8_lossy(&end_name)
                            ),
                            Some(cur.name.clone()),
                            Some(end_name.clone()),
                            None,
                            line as c_int,
                        );
                        // The stray end tag closes the current element:
                        // fall through to the normal end-element path
                        // (SAX end event + pop) and let the parent's
                        // content loop continue after this end tag.
                    }
                    // Matched or stray end tag: the current element
                    // closed — close it and resume the parent's content
                    // loop (or finish when it was the root).
                    if self.close_element_and_resume(&mut cur, &mut stack) {
                        return Ok(());
                    }
                }
                XmlToken::StartTag {
                    name: child_name,
                    attributes: child_attrs,
                    attr_end: child_attr_end,
                    attr_start: child_attr_start,
                    end_pos: child_end_pos,
                    empty: child_empty,
                    unterminated,
                } => {
                    if unterminated {
                        // Errors (incl. "Couldn't find end of Start Tag")
                        // were already raised; the child element FAILED
                        // to start (upstream xmlParseElementStart
                        // returned -1 — an unquoted/duplicate/invalid
                        // attribute construct, an over-long name, or a
                        // tag truncated by EOF). The construct may
                        // continue on a later push call: probes and
                        // eager-partial deliveries must not deliver.
                        if self.probe || self.partial_delivery {
                            self.set_truncated();
                            return Err(());
                        }
                        // UPSTREAM-PARITY (2.15 xmlParseContentInternal):
                        // a failed child start tag never opens an
                        // element — the parse simply continues scanning
                        // in the CURRENT element's content, so later
                        // structural errors (e.g. the stray end tag that
                        // closes this element) are still reported
                        // (DOMDocument_load_error2_gte2_12's fourth
                        // warning). No name was pushed for the child, so
                        // nothing is popped.
                        continue;
                    }
                    // Open the child element: heavy start-tag processing
                    // (SAX start event, name push, ns-scope mark).
                    let child = self.parse_element_start(
                        child_name,
                        child_attrs,
                        child_attr_end,
                        child_attr_start,
                        child_end_pos,
                        child_empty,
                    )?;
                    if child.empty {
                        // Self-closed `<a/>`: the close sequence runs
                        // immediately (the recursive version did the
                        // same inside the child's parse_element), and
                        // the CURRENT element's content loop continues.
                        self.close_open_element(&child);
                        continue;
                    }
                    // Non-empty child: descend one level — push the
                    // current element and parse the child as the new
                    // current element (no C-stack growth: the explicit
                    // stack holds the open frames).
                    stack.push(cur);
                    cur = child;
                }
                XmlToken::Characters(text) => {
                    // §16.5.3: sax_characters_text applies the NOBLANKS
                    // whitespace gate and dispatches with a raw pointer into
                    // the input for pure runs (no C-string copy).
                    self.sax_characters_text(&text);
                }
                XmlToken::Comment { data, unterminated } => {
                    if unterminated && (self.probe || self.partial_delivery) {
                        // See parse_prolog's Comment arm (SP-14.3.1-8).
                        self.set_truncated();
                        self.pop_name();
                        return Err(());
                    }
                    self.sax_comment(&data);
                }
                XmlToken::ProcessingInstruction {
                    target,
                    data,
                    unterminated,
                    ..
                } => {
                    // See parse_prolog's PI arm (KEY-3): an unterminated
                    // PI (no `?>`) pauses in probes; the element itself
                    // stays open (only the PI is incomplete).
                    if unterminated && (self.probe || self.partial_delivery) {
                        self.set_truncated();
                        return Err(());
                    }
                    self.sax_pi(&target, &data);
                }
                XmlToken::Cdata {
                    data, unterminated, ..
                } => {
                    if unterminated {
                        // "Premature end of data in CDATA section" was
                        // already recorded; the CDATA content is dropped.
                        // The section may continue on a later push call:
                        // probes and eager-partial deliveries must not
                        // deliver.
                        if self.probe || self.partial_delivery {
                            self.set_truncated();
                        }
                        self.pop_name();
                        return Err(());
                    }
                    self.sax_cdata(&data);
                }
                XmlToken::Reference(data) => {
                    self.parse_reference(&data)?;
                }
                XmlToken::Eof => {
                    // UPSTREAM-PARITY (xmlParseElement /
                    // xmlParseContentInternal): EOF inside an open
                    // element raises "Premature end of data in tag %s
                    // line %d" (77) BEFORE recovery closes the element —
                    // recovery only decides whether parsing continues,
                    // not whether the diagnostic fires (ext/simplexml +
                    // ext/dom xml_parsing_LIBXML_RECOVER expect the same
                    // warning block as the non-recover case). libxml2
                    // 2.9.14 raises it once per parse, after earlier
                    // errors too (2.12 skips it once the document is not
                    // well-formed); DOMDocument_load_error1 expects it
                    // after two tag mismatches. In an incremental
                    // probe (or eager-partial delivery) the end of the
                    // currently available input inside an open element
                    // pauses the parse (more data may complete it later;
                    // SP-14.3.1-6).
                    if self.probe || self.partial_delivery {
                        self.paused = true;
                        return Err(());
                    }
                    // UPSTREAM-PARITY (parser.c 2.9.14 xmlHaltParser): a
                    // halted parser is at XML_PARSER_EOF, and xmlParseElement
                    // returns before the "Premature end" check.
                    let report = if self.tokenizer.halted() {
                        false
                    } else if self.pull_document {
                        !self.premature_end_reported
                    } else {
                        (unsafe { (*self.ctxt).wellFormed }) != 0
                    };
                    if report {
                        self.premature_end_reported = true;
                        self.raise_error_now(
                            XML_FROM_PARSER,
                            XML_ERR_TAG_NOT_FINISHED,
                            xmlErrorLevel::XML_ERR_FATAL as c_int,
                            format!(
                                "Premature end of data in tag {} line {}\n",
                                String::from_utf8_lossy(&cur.name),
                                cur.open_line
                            ),
                            Some(cur.name.clone()),
                            None,
                            None,
                            cur.open_line as c_int,
                        );
                    }
                    if self.is_recovery() {
                        // Recovery closes the open element (each open
                        // level in turn reports/recovers the same way on
                        // its own Eof).
                        if self.close_element_and_resume(&mut cur, &mut stack) {
                            return Ok(());
                        }
                        continue;
                    }
                    self.pop_name();
                    return Err(());
                }
                XmlToken::DocType {
                    unterminated: dt_unterminated,
                    ..
                } => {
                    // KEY-2 (content-`<!`-markup rule): a `<!DOCTYPE` in
                    // element content is an invalid element start —
                    // upstream xmlParseStartTag fails the name at the
                    // '!' with XML_ERR_NAME_REQUIRED (68) and the doc
                    // becomes not well-formed (a DOCTYPE is only legal in
                    // the prolog). A body still truncated by the end of
                    // the available input pauses in probes (it may
                    // complete on a later push call — and would still be
                    // illegal here).
                    if dt_unterminated && (self.probe || self.partial_delivery) {
                        self.set_truncated();
                        self.pop_name();
                        return Err(());
                    }
                    let msg = self.start_tag_invalid_name_msg();
                    self.raise_error_now(
                        XML_FROM_PARSER,
                        XML_ERR_NAME_REQUIRED,
                        xmlErrorLevel::XML_ERR_FATAL as c_int,
                        msg.to_string(),
                        None,
                        None,
                        None,
                        0,
                    );
                    self.pop_name();
                    return Err(());
                }
                _ => {
                    // Ignore unexpected tokens in recovery mode
                    if !self.is_recovery() {
                        self.set_error(
                            XML_ERR_INTERNAL_ERROR,
                            "Unexpected token in element content",
                        );
                        self.pop_name();
                        return Err(());
                    }
                }
            }
        }
    }

    /// Process one element's START TAG: attribute substitution and namespace
    /// classification/validation, the SAX start event, the reader
    /// self-closed marker, and the parser-scoped namespace-stack mark.
    /// Returns the per-element context the slim wrapper needs to drive the
    /// content loop and the close sequence. Its large locals (attribute
    /// vectors, namespace tables) are dropped when it returns — BEFORE the
    /// recursion into the element's content — which is what keeps the
    /// per-nesting-level stack small (SP-14.3.1-7, bug65236).
    ///
    /// # SAFETY
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with valid
    ///   `sax`/`userData`; `myDoc` must be NULL or a valid `_xmlDoc`; `node`
    ///   may be NULL or a valid `_xmlNode` (passed to `tree::search_ns`);
    ///   the byte-slice inputs are owned by the caller and live for the
    ///   call.
    #[allow(clippy::too_many_arguments)]
    /// libxml2 2.9.14 `xmlParseElementStart`'s depth check, made before the
    /// start tag is parsed: with more than `xmlParserMaxDepth` elements open
    /// and no `XML_PARSE_HUGE`, it reports "Excessive depth in document"
    /// (`XML_ERR_INTERNAL_ERROR`) at the `<` and halts the parser
    /// (`xmlHaltParser`; disableSAX = 2 is this parser's stop). Only the pull
    /// parser (`xmlParseDocument`, `pull_document`) has this check: C's push
    /// parser (`xmlParseTryOrFinish`: ext/xml, XMLReader) relies on
    /// `nodePush` in the SAX2 tree builder alone (sax/default.rs
    /// `startElementNs`), so a SAX-only push parse has no limit.
    fn element_depth_exceeded(&mut self) -> bool {
        let (name_nr, options) = unsafe { ((*self.ctxt).nameNr, (*self.ctxt).options) };
        if !self.pull_document
            || c_uint::try_from(name_nr).unwrap_or(0) <= parser_max_depth()
            || options & crate::libxml2::abi::types::XML_PARSE_HUGE != 0
            || !self.tokenizer.at_element_start()
        {
            return false;
        }
        self.raise_error_now(
            XML_FROM_PARSER,
            crate::libxml2::abi::types::XML_ERR_INTERNAL_ERROR,
            xmlErrorLevel::XML_ERR_FATAL as c_int,
            excessive_depth_msg(),
            None,
            None,
            None,
            parser_max_depth().cast_signed(),
        );
        unsafe { (*self.ctxt).disableSAX = 2 };
        true
    }

    pub(crate) fn parse_element_start(
        &mut self,
        name: Vec<u8>,
        attributes: Vec<(Vec<u8>, Vec<u8>)>,
        attr_end: Vec<usize>,
        attr_start: Vec<usize>,
        end_pos: usize,
        empty: bool,
    ) -> Result<OpenElement, ()> {
        self.parse_element_start_inner(name, attributes, attr_end, attr_start, end_pos, empty, true)
    }

    /// `parse_element_start` with the name-stack push under caller control.
    ///
    /// Upstream splits the work: `xmlParseStartTag2` parses the name and
    /// attributes, dispatches `startElementNs` and returns; the `>`/`/`
    /// handling and the `nameNsPush` happen in the START_TAG ARM. A tag whose
    /// end is missing therefore still fires its start event, but never opens an
    /// element — the arm reports `XML_ERR_GT_REQUIRED` and calls `nodePop`
    /// instead (`starttag-trunc-name`). The push driver passes `push_name =
    /// false` for that shape.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn parse_element_start_inner(
        &mut self,
        name: Vec<u8>,
        attributes: Vec<(Vec<u8>, Vec<u8>)>,
        attr_end: Vec<usize>,
        attr_start: Vec<usize>,
        end_pos: usize,
        empty: bool,
        push_name: bool,
    ) -> Result<OpenElement, ()> {
        // Line where this element's start tag appeared (used for upstream
        // "Opening and ending tag mismatch: X line N and Y" diagnostics).
        let open_line = {
            let (l, _, _) = self.tokenizer.current_pos();
            l
        };
        // Push element name onto the context name stack
        if push_name {
            self.push_name(&name);
        }

        // SAX1 vs SAX2 element dispatch follows upstream xmlCtxtInitializeLate
        // (parser.c). SAX1 consumers (PHP xml_parser_create, non-namespace
        // expat-compat) receive the raw QName and the full attribute list with
        // xmlns declarations as ordinary attributes and NO namespace
        // processing — upstream xmlParseStartTag. bug50576/bug72714.
        let sax2 = self.sax2_mode();

        // UPSTREAM-PARITY: attribute values are parsed with
        // xmlParseAttValueInternal, which substitutes character references
        // always, predefined entities always, and declared entities when
        // XML_PARSE_NOENT is set. The tokenizer scans the raw value, so the
        // substitution happens here.
        let mut new_attributes: Vec<(Vec<u8>, Vec<u8>, bool)> =
            Vec::with_capacity(attributes.len());
        for (idx, (n, v)) in attributes.into_iter().enumerate() {
            // UPSTREAM-PARITY (parser.c xmlParseStartTag2): an attribute value
            // containing a reference is duplicated and passed to the SAX
            // layer with a non-NULL valueEnd, which forces the non-compact
            // xmlNodeParseAttValue path (R-000120).
            let had_ref = v.contains(&b'&');
            let value_start = attr_start.get(idx).copied().unwrap_or(0);
            // UPSTREAM-PARITY (parser.c xmlParseAttValueInternal): a
            // DTD-declared non-CDATA attribute type (ID/IDREF(S)/ENTITY/ENTITIES/
            // NMTOKEN(S)/NOTATION/enumeration) normalizes its value — literal
            // whitespace and &#x20; collapse to a single space and lead/trail
            // spaces are trimmed, while &#x9;/&#xA;/&#xD; character references
            // survive as literal control chars (c14n-20 inC14N4).
            //
            // The SAX1 scanner xmlParseStartTag does NOT consult the DTD at
            // all: it reads every value through `xmlParseAttribute` ->
            // `xmlParseAttValue` -> `xmlParseAttValueInternal(..., special = 0,
            // ...)`, for which `normalize` is false — so a SAX1 consumer sees
            // the value with its runs and its leading/trailing spaces intact
            // (court inC14N4 `-s sax1`).
            let normalize = sax2
                && self
                    .attr_type_for(&name, &n)
                    .map(|t| {
                        t > crate::libxml2::abi::types::xmlAttributeType::XML_ATTRIBUTE_CDATA
                            as c_int
                    })
                    .unwrap_or(false);
            // UPSTREAM-PARITY (xmlParseStartTag2): `if (attvalue == NULL) goto
            // next_attr;` — an attribute whose value scan FAILED is dropped and
            // the rest of the tag is still parsed (its events are then
            // suppressed because the failure set disableSAX).
            let Some(value) = self.substitute_refs(&v, value_start, normalize)? else {
                continue;
            };
            new_attributes.push((n, value, had_ref));
        }
        let attributes = new_attributes;

        // Separate namespace declarations from regular attributes.
        let mut ns_decls: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        let mut regular_attrs: Vec<(Option<Vec<u8>>, Vec<u8>, Vec<u8>, bool)> = Vec::new();
        // Parallel to `regular_attrs`: the byte offset just past each
        // attribute value's closing quote (upstream's position for
        // namespace diagnostics).
        let mut attr_pos: Vec<usize> = Vec::new();

        // The element's QName split, computed ONCE for both the namespace
        // validation below and the SAX2 dispatch (`split_qname_bytes` is
        // upstream `xmlParseQNameHashed`'s rule).
        let (qname_prefix, element_local, qname_failed) = split_qname_bytes(&name);
        if sax2 {
            for (idx, (attr_name, attr_value, _had_ref)) in attributes.iter().enumerate() {
                // UPSTREAM-PARITY (parser.c xmlParseStartTag2): the default
                // namespace declaration warns when the URI is not absolute
                // (xmlns: URI %s is not absolute); the prefixed form warns only
                // in pedantic mode. The diagnostic is attributed to the position
                // just past the value's closing quote.
                if attr_name == b"xmlns" || attr_name.starts_with(b"xmlns:") {
                    if attr_name == b"xmlns" {
                        // UPSTREAM-PARITY (parser.c xmlParseStartTag2): a
                        // non-empty default namespace URI is first validated
                        // with xmlParseURI (a parse failure is xmlNsErr,
                        // XML_WAR_NS_URI at error level in libxml2 2.9.14,
                        // so php reports a Warning, not a Notice); only a URI that parses but lacks a
                        // scheme warns "not absolute" (xmlNsWarn, default
                        // namespace only — not pedantic-gated).
                        if !attr_value.is_empty()
                            && !crate::libxml2::abi::exports_uri::uri_reference_valid(
                                attr_value, false,
                            )
                        {
                            let pos = attr_end.get(idx).copied().unwrap_or(0);
                            self.raise_error_at(
                                XML_FROM_NAMESPACE,
                                XML_WAR_NS_URI,
                                xmlErrorLevel::XML_ERR_ERROR as c_int,
                                format!(
                                    "xmlns: '{}' is not a valid URI\n",
                                    String::from_utf8_lossy(attr_value)
                                ),
                                Some(attr_value.clone()),
                                None,
                                None,
                                0,
                                pos,
                            );
                        } else if !attr_value.is_empty() && !has_uri_scheme(attr_value) {
                            let pos = attr_end.get(idx).copied().unwrap_or(0);
                            self.raise_error_at(
                                XML_FROM_NAMESPACE,
                                XML_WAR_NS_URI_RELATIVE,
                                xmlErrorLevel::XML_ERR_WARNING as c_int,
                                format!(
                                    "xmlns: URI {} is not absolute\n",
                                    String::from_utf8_lossy(attr_value)
                                ),
                                Some(attr_value.clone()),
                                None,
                                None,
                                0,
                                pos,
                            );
                        }
                    } else {
                        // Prefixed declarations: xmlParseURISafe runs for any
                        // non-empty value; the relative-URI warning is
                        // pedantic-only (upstream xmlNsWarn under pedantic).
                        let prefix = &attr_name[b"xmlns:".len()..];
                        if !attr_value.is_empty()
                            && !crate::libxml2::abi::exports_uri::uri_reference_valid(
                                attr_value, false,
                            )
                        {
                            let pos = attr_end.get(idx).copied().unwrap_or(0);
                            self.raise_error_at(
                                XML_FROM_NAMESPACE,
                                XML_WAR_NS_URI,
                                xmlErrorLevel::XML_ERR_ERROR as c_int,
                                format!(
                                    "xmlns:{}: '{}' is not a valid URI\n",
                                    String::from_utf8_lossy(prefix),
                                    String::from_utf8_lossy(attr_value)
                                ),
                                Some(attr_value.clone()),
                                None,
                                None,
                                0,
                                pos,
                            );
                        } else if self.is_pedantic()
                            && !attr_value.is_empty()
                            && !has_uri_scheme(attr_value)
                        {
                            let pos = attr_end.get(idx).copied().unwrap_or(0);
                            self.raise_error_at(
                                XML_FROM_NAMESPACE,
                                XML_WAR_NS_URI_RELATIVE,
                                xmlErrorLevel::XML_ERR_WARNING as c_int,
                                format!(
                                    "xmlns:{}: URI {} is not absolute\n",
                                    String::from_utf8_lossy(prefix),
                                    String::from_utf8_lossy(attr_value)
                                ),
                                Some(attr_value.clone()),
                                None,
                                None,
                                0,
                                pos,
                            );
                        }
                    }
                }
                // UPSTREAM-PARITY (parser.c xmlParseStartTag2): namespace
                // declaration errors are reported (non-fatal) and the invalid
                // declaration is skipped. R-000166.
                if attr_name == b"xmlns" || attr_name.starts_with(b"xmlns:") {
                    let pos = attr_end.get(idx).copied().unwrap_or(0);
                    let xml_ns_uri = b"http://www.w3.org/XML/1998/namespace";
                    let xmlns_uri = b"http://www.w3.org/2000/xmlns/";
                    let (decl_prefix, decl_value): (Vec<u8>, Vec<u8>) = if attr_name == b"xmlns" {
                        (Vec::new(), attr_value.clone())
                    } else {
                        (attr_name[b"xmlns:".len()..].to_vec(), attr_value.clone())
                    };
                    let mut skip_decl = false;
                    if decl_prefix == b"xml" {
                        if decl_value != xml_ns_uri {
                            self.raise_error_at(
                                XML_FROM_NAMESPACE,
                                XML_NS_ERR_XML_NAMESPACE as c_int,
                                xmlErrorLevel::XML_ERR_ERROR as c_int,
                                "xml namespace prefix mapped to wrong URI\n".to_string(),
                                None,
                                None,
                                None,
                                0,
                                pos,
                            );
                        }
                        skip_decl = true;
                    } else if decl_value == xml_ns_uri {
                        if attr_name == b"xmlns" {
                            // Default xmlns with the xml namespace URI.
                            self.raise_error_at(
                                XML_FROM_NAMESPACE,
                                XML_NS_ERR_XML_NAMESPACE as c_int,
                                xmlErrorLevel::XML_ERR_ERROR as c_int,
                                "xml namespace URI cannot be the default namespace\n".to_string(),
                                None,
                                None,
                                None,
                                0,
                                pos,
                            );
                        } else {
                            self.raise_error_at(
                                XML_FROM_NAMESPACE,
                                XML_NS_ERR_XML_NAMESPACE as c_int,
                                xmlErrorLevel::XML_ERR_ERROR as c_int,
                                "xml namespace URI mapped to wrong prefix\n".to_string(),
                                None,
                                None,
                                None,
                                0,
                                pos,
                            );
                        }
                        skip_decl = true;
                    } else if decl_prefix == b"xmlns" {
                        self.raise_error_at(
                            XML_FROM_NAMESPACE,
                            XML_NS_ERR_XML_NAMESPACE as c_int,
                            xmlErrorLevel::XML_ERR_ERROR as c_int,
                            "redefinition of the xmlns prefix is forbidden\n".to_string(),
                            None,
                            None,
                            None,
                            0,
                            pos,
                        );
                        skip_decl = true;
                    } else if decl_value == xmlns_uri {
                        self.raise_error_at(
                            XML_FROM_NAMESPACE,
                            XML_NS_ERR_XML_NAMESPACE as c_int,
                            xmlErrorLevel::XML_ERR_ERROR as c_int,
                            "reuse of the xmlns namespace name is forbidden\n".to_string(),
                            None,
                            None,
                            None,
                            0,
                            pos,
                        );
                        skip_decl = true;
                    } else if decl_value.is_empty() && attr_name != b"xmlns" {
                        // UPSTREAM-PARITY: only PREFIXED declarations with an
                        // empty URI are errors (xmlns:p=""); the default
                        // xmlns="" legitimately undeclares the default
                        // namespace (R-000166).
                        self.raise_error_at(
                            XML_FROM_NAMESPACE,
                            XML_NS_ERR_XML_NAMESPACE as c_int,
                            xmlErrorLevel::XML_ERR_ERROR as c_int,
                            format!(
                                "xmlns:{}: Empty XML namespace is not allowed\n",
                                String::from_utf8_lossy(&decl_prefix)
                            ),
                            // upstream xmlNsErr(..., attname, ...) — the
                            // prefixed attribute's LOCAL name is str1.
                            Some(decl_prefix.clone()),
                            None,
                            None,
                            0,
                            pos,
                        );
                        skip_decl = true;
                    }
                    if skip_decl {
                        continue;
                    }
                }
                if attr_name == b"xmlns" {
                    // Default namespace declaration: xmlns="uri"
                    if self.ns_decl_is_redundant(b"", &attr_value) {
                        continue;
                    }
                    ns_decls.push((Vec::new(), attr_value.clone()));
                } else if let Some(prefix) = attr_name.strip_prefix(b"xmlns:") {
                    // Prefixed namespace declaration: xmlns:prefix="uri"
                    if self.ns_decl_is_redundant(prefix, &attr_value) {
                        continue;
                    }
                    ns_decls.push((prefix.to_vec(), attr_value.clone()));
                } else {
                    // Regular attribute
                    // Split qualified name into prefix and localname
                    if let Some(colons) = attr_name.iter().position(|&b| b == b':') {
                        let prefix = attr_name[..colons].to_vec();
                        if prefix == b"xml" {
                            // UPSTREAM-PARITY: using the xml: prefix materializes
                            // the xml namespace on the document (visible in
                            // --debug dumps as a document-level namespace).
                            self.ensure_doc_xml_ns();
                        }
                        let localname = attr_name[colons + 1..].to_vec();
                        regular_attrs.push((
                            Some(prefix),
                            localname,
                            attr_value.clone(),
                            *_had_ref,
                        ));
                        attr_pos.push(attr_end.get(idx).copied().unwrap_or(0));
                    } else {
                        regular_attrs.push((
                            None,
                            attr_name.clone(),
                            attr_value.clone(),
                            *_had_ref,
                        ));
                        attr_pos.push(attr_end.get(idx).copied().unwrap_or(0));
                    }
                }
            }

            // UPSTREAM-PARITY (parser.c xmlParseStartTag2): namespace prefixes
            // used on attributes and on the element itself must be declared by
            // this tag's declarations or by an ancestor's; otherwise
            // XML_NS_ERR_UNDEFINED_NAMESPACE is raised. The xml prefix is
            // always bound. Rejected declarations (empty xmlns:p="", wrong
            // xml/xmlns bindings) are skipped above, so they correctly count as
            // undeclared. R-000166.
            let parent_node = unsafe { (*self.ctxt).node };
            let my_doc = unsafe { (*self.ctxt).myDoc };
            // Ancestor prefixes from the parser-scoped namespace stack (pure-SAX
            // parses have no tree; upstream keeps this on ctxt->nsTab).
            // Snapshot BEFORE the current element's own declarations are pushed
            // (they are checked separately via `ns_decls`).
            let ancestor_prefixes: Vec<Vec<u8>> = self
                .ns_scope
                .iter()
                .rev()
                .map(|(dp, _)| dp.clone())
                .collect();
            let prefix_declared = |prefix: &[u8]| -> bool {
                if prefix == b"xml" {
                    return true;
                }
                if ns_decls.iter().any(|(dp, _)| dp == prefix) {
                    return true;
                }
                if parent_node.is_null() {
                    // Pure-SAX parse (no tree): the ancestor declarations live on
                    // the parser-scoped namespace stack (upstream ctxt->nsTab).
                    return ancestor_prefixes.iter().any(|dp| dp == prefix);
                }
                if !parent_node.is_null() {
                    // SAFETY: the document and parent are valid; the prefix is
                    // NUL-terminated for the search.
                    let mut prefix_c = prefix.to_vec();
                    prefix_c.push(0);
                    let ns = unsafe {
                        crate::libxml2::xml::tree::search_ns(
                            my_doc,
                            parent_node,
                            prefix_c.as_ptr() as *const xmlChar,
                        )
                    };
                    return !ns.is_null();
                }
                false
            };
            if qname_failed {
                // Upstream xmlParseQNameHashed: a Name that is not a QName keeps
                // its WHOLE span as the element name, drops the prefix and
                // reports XML_NS_ERR_QNAME. Only then does the namespace
                // validation below run — with no prefix to resolve, so it stays
                // silent (only the code-202 error is observed). SAX1's
                // `xmlParseStartTag` scans a plain Name and never reports this.
                self.raise_error_at(
                    XML_FROM_NAMESPACE,
                    XML_NS_ERR_QNAME,
                    xmlErrorLevel::XML_ERR_ERROR as c_int,
                    format!(
                        "Failed to parse QName '{}'\n",
                        String::from_utf8_lossy(&name)
                    ),
                    Some(name.clone()),
                    None,
                    None,
                    0,
                    end_pos,
                );
            }
            for (i, (prefix, localname, _, _)) in regular_attrs.iter().enumerate() {
                if let Some(p) = prefix {
                    if !prefix_declared(p) {
                        let pos = attr_pos.get(i).copied().unwrap_or(end_pos);
                        self.raise_error_at(
                            XML_FROM_NAMESPACE,
                            XML_NS_ERR_UNDEFINED_NAMESPACE as c_int,
                            xmlErrorLevel::XML_ERR_ERROR as c_int,
                            format!(
                                "Namespace prefix {} for {} on {} is not defined\n",
                                String::from_utf8_lossy(p),
                                String::from_utf8_lossy(localname),
                                String::from_utf8_lossy(&element_local)
                            ),
                            Some(p.clone()),
                            // upstream xmlNsErr(..., prefix, name, node_name):
                            // str2 is the ATTRIBUTE's local name, str3 the
                            // element's.
                            Some(localname.clone()),
                            Some(element_local.clone()),
                            0,
                            pos,
                        );
                    }
                }
            }
            if let Some(prefix) = qname_prefix.as_deref() {
                if !prefix_declared(prefix) {
                    self.raise_error_at(
                        XML_FROM_NAMESPACE,
                        XML_NS_ERR_UNDEFINED_NAMESPACE as c_int,
                        xmlErrorLevel::XML_ERR_ERROR as c_int,
                        format!(
                            "Namespace prefix {} on {} is not defined\n",
                            String::from_utf8_lossy(prefix),
                            String::from_utf8_lossy(&element_local)
                        ),
                        Some(prefix.to_vec()),
                        // upstream xmlNsErr(..., prefix, name, NULL): str2 is
                        // the element's LOCAL name.
                        Some(element_local.clone()),
                        None,
                        0,
                        end_pos,
                    );
                }
            }

            // UPSTREAM-PARITY: elements using the xml: prefix materialize the
            // xml namespace on the document as well.
            if name.starts_with(b"xml:") {
                self.ensure_doc_xml_ns();
            }
        } // end of the SAX2-only namespace classification + validation region

        // Upstream xmlParseStartTag2's duplicate-attribute scan runs AFTER the
        // whole attribute list has been parsed (and after every per-attribute
        // namespace diagnostic), so "Attribute %s redefined" is raised here,
        // not with the tag's other scan errors.
        self.raise_deferred_errors_matching(&[
            crate::libxml2::abi::types::XML_ERR_ATTRIBUTE_REDEFINED,
        ]);

        // UPSTREAM-PARITY (parser.c xmlParseStartTag2 / xmlParseAttribute):
        // an `xml:space` attribute on the start tag writes this element's
        // freshly pushed space slot. The SAX2 path matches (prefix `xml`,
        // local `space`); the SAX1 path matches the raw QName `xml:space`,
        // because xmlParseStartTag does no namespace processing. An invalid
        // value is a warning upstream (XML_WAR_SPACE_VALUE) and leaves the
        // slot at -1.
        for (attr_name, attr_value, _) in attributes.iter() {
            let is_xml_space = if sax2 {
                let (attr_prefix, attr_local, attr_failed) = split_qname_bytes(attr_name);
                !attr_failed
                    && attr_prefix.as_deref() == Some(b"xml" as &[u8])
                    && attr_local.as_slice() == b"space"
            } else {
                attr_name.as_slice() == b"xml:space"
            };
            if !is_xml_space {
                continue;
            }
            unsafe {
                let space = (*self.ctxt).space;
                if !space.is_null() {
                    if attr_value.as_slice() == b"default" {
                        *space = 0;
                    } else if attr_value.as_slice() == b"preserve" {
                        *space = 1;
                    }
                }
            }
            break;
        }

        // Fire startElement SAX event. The default SAX2 handler manages
        // nodeTab/nodeNr internally. For SAX2 parses the element's own
        // namespace declarations are registered on the parser-scoped
        // namespace stack afterwards, so that pure-SAX consumers (no tree,
        // `ctxt->node == NULL`) resolve ancestor-declared prefixes — PHP's
        // expat-compat `xml_parser_create_ns` (bug25666/xml009/xml010).
        let ns_scope_mark = self.ns_scope.len();
        if sax2 {
            self.sax_start_element(
                &name,
                &attributes,
                &regular_attrs,
                &ns_decls,
                qname_prefix,
                element_local,
                end_pos,
            );
            if unsafe { (*self.ctxt).node }.is_null() {
                self.ns_scope.extend(ns_decls.iter().cloned());
            }
        } else {
            // SAX1 dispatch: raw QName + every attribute (xmlns included).
            self.sax1_start_element(&name, &attributes, end_pos);
        }

        // UPSTREAM-PARITY (xmlreader.c): the XML reader is streaming, so it
        // distinguishes a self-closed `<a/>` start (NO END_ELEMENT event)
        // from an explicitly closed `<a></a>` (END_ELEMENT fires). The
        // whole-tree reader rebuilds events from the parsed tree, which
        // cannot tell the two forms apart — during a reader parse
        // (ctxt->parseMode == XML_PARSE_READER, set by reader/mod.rs) the
        // just-created element node is recorded so the reader's event
        // builder can suppress the END event for self-closed elements.
        if empty
            && unsafe { (*self.ctxt).parseMode }
                == crate::libxml2::abi::types::xmlParserMode::XML_PARSE_READER as c_int
        {
            let node = unsafe { (*self.ctxt).node };
            if !node.is_null() {
                crate::libxml2::xml::parser::helpers::mark_self_closed(
                    unsafe { (*self.ctxt).myDoc },
                    node,
                );
            }
        }

        Ok(OpenElement {
            name,
            open_line,
            ns_scope_mark,
            empty,
        })
    }

    /// Look up the DTD-declared attribute type for `(element, attribute)`,
    /// if any (from the internal-subset `<!ATTLIST>` declarations recorded in
    /// `dtd_attr_types`).
    fn attr_type_for(&self, elem: &[u8], attr: &[u8]) -> Option<c_int> {
        self.dtd_attr_types
            .iter()
            .find(|(n, _)| n.as_slice() == elem)
            .and_then(|(_, attrs)| {
                attrs
                    .iter()
                    .find(|(n, _)| n.as_slice() == attr)
                    .map(|(_, t)| *t)
            })
    }

    /// Substitute entity and character references in an attribute value,
    /// applying attribute-type whitespace normalization when `normalize` is
    /// set (upstream `xmlParseAttValueInternal` with
    /// `(special & XML_SPECIAL_TYPE_MASK) > XML_ATTRIBUTE_CDATA`).
    ///
    /// # UPSTREAM-PARITY
    ///
    /// Mirrors libxml2's `xmlParseAttValueInternal`: character references are
    /// always substituted, the five predefined entities are always
    /// substituted, and other entities are substituted when `XML_PARSE_NOENT`
    /// is set. Unresolvable references are left as-is (they would be reported
    /// through the SAX reference callback by the full implementation).
    ///
    /// Returns `Err(())` when a referenced entity's content is not allowed in
    /// an attribute value (a `<` in entity content, upstream
    /// `XML_ERR_LT_IN_ATTRIBUTE`).
    ///
    /// `value_start_pos` is the document byte offset just after the
    /// attribute's opening quote — the caret for the `<`-in-entity error
    /// points at the `&` of the offending reference (R-000121).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; `myDoc`
    ///   must be NULL or a valid `_xmlDoc` whose entity table is initialized
    ///   (`entities::get_entity`); `value` is a caller-owned byte slice;
    ///   entity `content` pointers (from `get_entity` and
    ///   `get_entity_content`) are read as NUL-terminated strings while the
    ///   entity is live.
    /// Upstream `xmlLookupGeneralEntity`: the predefined entities, then the SAX
    /// `getEntity` handler, then the document's entity table.
    ///
    /// # Safety
    ///
    /// `self.ctxt` must be a valid, initialized `_xmlParserCtxt`.
    fn lookup_general_entity(&self, name: &[u8]) -> *mut crate::libxml2::abi::structs::_xmlEntity {
        let name_cstr = Self::vec_to_cstr_null(name);
        let ent = unsafe {
            let pre = crate::libxml2::abi::exports_misc::xmlGetPredefinedEntity(name_cstr);
            if !pre.is_null() {
                pre
            } else {
                let sax = &*(*self.ctxt).sax;
                let ctx = (*self.ctxt).userData;
                // Upstream consults `sax->getEntity` first and falls back to
                // `xmlSAX2GetEntity` (the DOCUMENT's table) only when the
                // handler is absent. A consumer that installs NO `getEntity` (a
                // plain SAX2 recorder, the pushdiff probe) must still resolve
                // entities declared in the document, while an installed handler
                // keeps its side effects (PHP's expat-compat contract).
                if sax.getEntity.is_some() {
                    SaxDispatcher::get_entity(sax, ctx, name_cstr)
                } else {
                    crate::libxml2::xml::tree::get_doc_entity((*self.ctxt).myDoc, name_cstr)
                }
            }
        };
        if !name_cstr.is_null() {
            unsafe { crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void) };
        }
        ent
    }

    /// Substitute the references of an attribute value.
    ///
    /// Returns `Ok(None)` when upstream's `xmlParseAttValueInternal` FAILED and
    /// the caller must skip the attribute (`if (attvalue == NULL) goto
    /// next_attr;` in xmlParseStartTag2) — the fatal has already been raised, so
    /// the remaining attributes are still scanned and the tag still completes,
    /// but `disableSAX` suppresses its events (`attr-undef`).
    fn substitute_refs(
        &mut self,
        value: &[u8],
        value_start_pos: usize,
        normalize: bool,
    ) -> Result<Option<Vec<u8>>, ()> {
        let mut out = Vec::with_capacity(value.len());
        // Whitespace-collapse state for the `normalize` mode: `in_space` is
        // true when the last character emitted to `out` was a (collapsed)
        // space; `has_content` is true once any non-space byte was emitted
        // (gates leading-whitespace trimming).
        let mut in_space = false;
        let mut has_content = false;
        let mut i = 0usize;
        while i < value.len() {
            if value[i] == b'&' {
                if let Some(semi) = value[i..].iter().position(|&b| b == b';') {
                    let inner = &value[i + 1..i + semi];
                    let mut replaced: Option<Vec<u8>> = None;
                    // An entity's decoded text (XML_PARSE_NOENT).
                    let mut entity_rep: Option<Vec<u8>> = None;
                    if inner.starts_with(b"#") {
                        // Character reference: &#N; or &#xH;
                        let num = &inner[1..];
                        let codepoint = if num.starts_with(b"x") || num.starts_with(b"X") {
                            u32::from_str_radix(&String::from_utf8_lossy(&num[1..]), 16).ok()
                        } else {
                            String::from_utf8_lossy(num).parse::<u32>().ok()
                        };
                        if let Some(cp) = codepoint {
                            if is_valid_xml_char(cp) {
                                if let Some(ch) = char::from_u32(cp) {
                                    let mut buf = [0u8; 4];
                                    let text = ch.encode_utf8(&mut buf).as_bytes().to_vec();
                                    // UPSTREAM-PARITY (xmlParseAttValueInternal):
                                    // a literal `&#38;` is re-encoded as `&#38;`
                                    // unless entity substitution was requested,
                                    // so the tree builder can tell it from a raw
                                    // `&` (SAX2.c xmlNodeParseContent re-parses
                                    // it). `attr-amp` pins `value=&#38;<`.
                                    replaced = Some(
                                        if cp == u32::from(b'&')
                                            && (self.options & XML_PARSE_NOENT) == 0
                                        {
                                            b"&#38;".to_vec()
                                        } else {
                                            text
                                        },
                                    );
                                }
                            }
                        }
                    } else {
                        // Named entity: predefined ones always, others when NOENT.
                        match inner {
                            // UPSTREAM-PARITY (xmlParseAttValueInternal):
                            // the predefined `&` is re-encoded as `&#38;`
                            // unless entity substitution was requested.
                            b"amp" => {
                                replaced = Some(if (self.options & XML_PARSE_NOENT) == 0 {
                                    b"&#38;".to_vec()
                                } else {
                                    b"&".to_vec()
                                })
                            }
                            b"lt" => replaced = Some(b"<".to_vec()),
                            b"gt" => replaced = Some(b">".to_vec()),
                            b"quot" => replaced = Some(b"\"".to_vec()),
                            b"apos" => replaced = Some(b"'".to_vec()),
                            _ => {
                                // UPSTREAM-PARITY: xmlParseAttValueInternal
                                // resolves the entity through
                                // xmlLookupGeneralEntity to check its content
                                // for `<` regardless of XML_PARSE_NOENT, so the
                                // lookup does NOT depend on a document being
                                // attached (the pushdiff probe installs no
                                // getEntity and keeps myDoc NULL).
                                let ent = self.lookup_general_entity(inner);
                                if ent.is_null() {
                                    // UPSTREAM-PARITY (xmlLookupGeneralEntity ->
                                    // xmlHandleUndeclaredEntity): an unresolvable
                                    // reference in an ATTRIBUTE VALUE is
                                    // diagnosed with the DTD-state severity and
                                    // the attribute is then DROPPED. A fatal
                                    // raise leaves disableSAX set, so the tag
                                    // still completes but dispatches no event.
                                    self.raise_undeclared_entity_at(
                                        inner,
                                        Some(value_start_pos + i + semi + 1),
                                    );
                                    return Ok(None);
                                }
                                let ref_pos = value_start_pos + i + semi + 1;
                                let (etype, content) = unsafe { ((*ent).etype, (*ent).content) };
                                let content_bytes: Option<Vec<u8>> = if content.is_null() {
                                    None
                                } else {
                                    Some(unsafe {
                                        core::ffi::CStr::from_ptr(content as *const c_char)
                                            .to_bytes()
                                            .to_vec()
                                    })
                                };
                                // libxml2 2.9.14 parser.c xmlParseEntityRef,
                                // in an attribute value: an external entity
                                // is an error, so is an internal one whose
                                // text holds a '<' (raised once; the
                                // attribute is then dropped).
                                if !self.attr_entity_ref_checks(ent, inner, ref_pos) {
                                    return Ok(None);
                                }
                                let depth = unsafe { (*self.ctxt).depth } + 1;
                                if (self.options & XML_PARSE_NOENT) != 0 {
                                    // xmlParseAttValueComplex with
                                    // replaceEntities: the entity's text
                                    // with its own references decoded
                                    // (xmlStringDecodeEntities).
                                    match content_bytes {
                                        Some(c)
                                            if etype != XML_INTERNAL_PREDEFINED_ENTITY as c_int =>
                                        {
                                            entity_rep = Some(
                                                self.decode_entity_refs(&c, depth, ref_pos, true)
                                                    .unwrap_or_default(),
                                            );
                                        }
                                        // libxml2 2.9.14 entities.c
                                        // xmlCreateEntity: an entity declared
                                        // `""` has the empty string as its
                                        // content, which the reference
                                        // becomes.
                                        _ => replaced = Some(Vec::new()),
                                    }
                                } else if let Some(c) = content_bytes {
                                    // Without substitution, an entity not
                                    // checked yet is decoded once for its
                                    // errors, and is checked from then on
                                    // (ent->checked).
                                    let flags = unsafe { (*ent).flags };
                                    if flags & XML_ENT_ATTR_CHECKED_2914 == 0 {
                                        let rep = self.decode_entity_refs(&c, depth, ref_pos, true);
                                        unsafe { (*ent).flags |= XML_ENT_ATTR_CHECKED_2914 };
                                        if rep.is_none() {
                                            unsafe { *(*ent).content = 0 };
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(rep) = entity_rep {
                        // xmlParseAttValueComplex: the decoded text goes in
                        // with each tab, LF and CR as a space; a normalized
                        // value then has its space runs collapsed
                        // (xmlAttrNormalizeSpace2).
                        for &b in &rep {
                            let b = if matches!(b, b'\t' | b'\n' | b'\r') {
                                b' '
                            } else {
                                b
                            };
                            if normalize && b == b' ' {
                                if has_content && !in_space {
                                    out.push(b' ');
                                    in_space = true;
                                }
                            } else {
                                out.push(b);
                                has_content = true;
                                in_space = false;
                            }
                        }
                        i += semi + 1;
                        continue;
                    }
                    if let Some(r) = replaced {
                        // Character/entity reference emission. A `&#x20;`
                        // (space ref) under `normalize` collapses as
                        // whitespace (upstream xmlParseAttValueInternal's
                        // val == ' ' arm); any other replacement — including
                        // `&#x9;`/`&#xA;`/`&#xD;` control-char refs and entity
                        // content — is emitted literally and breaks any
                        // pending whitespace run (in_space = 0).
                        if normalize && r == b" " {
                            if has_content && !in_space {
                                out.push(b' ');
                                in_space = true;
                            }
                        } else {
                            out.extend_from_slice(&r);
                            if !r.is_empty() {
                                has_content = true;
                                in_space = false;
                            }
                        }
                        i += semi + 1;
                        continue;
                    }
                }
            }
            // Literal byte. Under `normalize`, literal whitespace (space or
            // a control char) collapses to a single space and leading/trailing
            // whitespace is dropped; otherwise it is copied verbatim (CDATA
            // and undeclared types preserve the raw value).
            let b = value[i];
            if normalize && b <= b' ' {
                if has_content && !in_space {
                    out.push(b' ');
                    in_space = true;
                }
            } else {
                out.push(b);
                has_content = true;
                in_space = false;
            }
            i += 1;
        }
        // UPSTREAM-PARITY (xmlParseAttValueInternal): a trailing whitespace
        // run under `normalize` is trimmed (the final inSpace collapse).
        if normalize && in_space {
            out.pop();
        }
        Ok(Some(out))
    }

    /// libxml2 2.9.14 parser.c xmlParseReference's `was_checked` re-parse
    /// of an internal entity that has no children: the content is parsed in
    /// the document (xmlParseBalancedChunkMemoryInternal with no list) so
    /// its errors are reported, and what it builds is freed. A loop is
    /// fatal and stops the parse.
    fn reparse_checked_entity(&mut self, ent: *mut _xmlEntity) -> Result<(), ()> {
        let bytes = unsafe { core::ffi::CStr::from_ptr((*ent).content as *const c_char) }
            .to_bytes()
            .to_vec();
        let ret = unsafe {
            crate::libxml2::abi::exports_parserint::parse_entity_chunk(
                self.ctxt,
                (*ent).doc,
                &bytes,
                self.options,
            )
        };
        match ret {
            Ok(list) => {
                if !list.is_null() {
                    unsafe { crate::libxml2::xml::tree::free_node_list(list) };
                }
                Ok(())
            }
            Err(XML_ERR_ENTITY_LOOP) => {
                let (_, _, dpos) = self.tokenizer.current_pos();
                self.raise_error_at(
                    XML_FROM_PARSER,
                    XML_ERR_ENTITY_LOOP,
                    xmlErrorLevel::XML_ERR_FATAL as c_int,
                    "Detected an entity reference loop\n".to_string(),
                    None,
                    None,
                    None,
                    0,
                    dpos.saturating_sub(1),
                );
                Err(())
            }
            Err(_) => Ok(()),
        }
    }

    /// libxml2 2.9.14 parser.c `xmlParseEntityRef`'s checks of a general
    /// entity `ent` referenced as `&name;` in an attribute value, raised at
    /// `pos` (just past the reference): an unparsed entity, an external
    /// parsed one, and an internal one whose text holds a `<`. Returns false
    /// for the last, whose attribute the caller drops.
    fn attr_entity_ref_checks(&mut self, ent: *mut _xmlEntity, name: &[u8], pos: usize) -> bool {
        let (etype, content) = unsafe { ((*ent).etype, (*ent).content) };
        let shown = String::from_utf8_lossy(name).into_owned();
        let (code, msg) = if etype == XML_EXTERNAL_GENERAL_UNPARSED_ENTITY as c_int {
            (
                crate::libxml2::abi::types::XML_ERR_UNPARSED_ENTITY,
                format!("Entity reference to unparsed entity {shown}\n"),
            )
        } else if etype == XML_EXTERNAL_GENERAL_PARSED_ENTITY as c_int {
            (
                crate::libxml2::abi::types::XML_ERR_ENTITY_IS_EXTERNAL,
                format!("Attribute references external entity '{shown}'\n"),
            )
        } else if etype != XML_INTERNAL_PREDEFINED_ENTITY as c_int
            && !content.is_null()
            && unsafe { core::ffi::CStr::from_ptr(content as *const c_char) }
                .to_bytes()
                .contains(&b'<')
        {
            (
                crate::libxml2::abi::types::XML_ERR_LT_IN_ATTRIBUTE,
                format!("'<' in entity '{shown}' is not allowed in attributes values\n"),
            )
        } else {
            return true;
        };
        self.raise_error_at(
            XML_FROM_PARSER,
            code,
            xmlErrorLevel::XML_ERR_FATAL as c_int,
            msg,
            Some(name.to_vec()),
            None,
            None,
            0,
            pos,
        );
        code != crate::libxml2::abi::types::XML_ERR_LT_IN_ATTRIBUTE
    }

    /// libxml2 2.9.14 parser.c `xmlStringDecodeEntities(ctxt, s,
    /// XML_SUBSTITUTE_REF, 0, 0, 0)` for the text of an entity referenced in
    /// an attribute value: character references become their characters,
    /// a predefined entity its character, a general entity its own text
    /// decoded one level deeper (with xmlParseStringEntityRef's checks), and
    /// an entity without text (external, unparsed) stays `&name;`. An
    /// undeclared one adds nothing. Errors are raised at `pos`, the end of
    /// the attribute's reference. Past 40 levels (1024 under
    /// XML_PARSE_HUGE) the reference is a loop: `None`, and each entity on
    /// the way is emptied (`ent->content[0] = 0`).
    fn decode_entity_refs(
        &mut self,
        s: &[u8],
        depth: c_int,
        pos: usize,
        report: bool,
    ) -> Option<Vec<u8>> {
        let huge = (self.options & XML_PARSE_HUGE) != 0;
        if (depth > 40 && !huge) || depth > 1024 {
            if !report {
                return None;
            }
            self.raise_error_at(
                XML_FROM_PARSER,
                XML_ERR_ENTITY_LOOP,
                xmlErrorLevel::XML_ERR_FATAL as c_int,
                "Detected an entity reference loop\n".to_string(),
                None,
                None,
                None,
                0,
                pos,
            );
            return None;
        }
        let mut out = Vec::with_capacity(s.len());
        let mut i = 0usize;
        while i < s.len() {
            if s[i] != b'&' {
                out.push(s[i]);
                i += 1;
                continue;
            }
            let Some(n) = s[i + 1..].iter().position(|&c| c == b';') else {
                out.push(s[i]);
                i += 1;
                continue;
            };
            let name = &s[i + 1..i + 1 + n];
            i += n + 2;
            if let Some(num) = name.strip_prefix(b"#") {
                // xmlParseStringCharRef.
                let cp = match num.strip_prefix(b"x") {
                    Some(hex) => core::str::from_utf8(hex)
                        .ok()
                        .and_then(|h| u32::from_str_radix(h, 16).ok()),
                    None => core::str::from_utf8(num).ok().and_then(|d| d.parse().ok()),
                };
                if let Some(ch) = cp
                    .filter(|&c| is_valid_xml_char(c))
                    .and_then(char::from_u32)
                {
                    out.extend_from_slice(ch.encode_utf8(&mut [0u8; 4]).as_bytes());
                    continue;
                }
                let value = cp.unwrap_or(0);
                if !report {
                    return None;
                }
                self.raise_error_at(
                    XML_FROM_PARSER,
                    crate::libxml2::abi::types::XML_ERR_INVALID_CHAR,
                    xmlErrorLevel::XML_ERR_FATAL as c_int,
                    format!("xmlParseStringCharRef: invalid xmlChar value {value}\n"),
                    None,
                    None,
                    None,
                    c_int::try_from(value).unwrap_or(c_int::MAX),
                    pos,
                );
                return None;
            }
            let ent = self.lookup_general_entity(name);
            if ent.is_null() {
                if report {
                    self.raise_undeclared_entity_at(name, Some(pos));
                }
                continue;
            }
            let (etype, content) = unsafe { ((*ent).etype, (*ent).content) };
            if etype == XML_INTERNAL_PREDEFINED_ENTITY as c_int {
                if !content.is_null() {
                    out.push(unsafe { *content });
                }
                continue;
            }
            if report {
                let _ = self.attr_entity_ref_checks(ent, name, pos);
            }
            if content.is_null() {
                out.push(b'&');
                out.extend_from_slice(name);
                out.push(b';');
                continue;
            }
            let text = unsafe { core::ffi::CStr::from_ptr(content as *const c_char) }
                .to_bytes()
                .to_vec();
            if let Some(rep) = self.decode_entity_refs(&text, depth + 1, pos, report) {
                out.extend_from_slice(&rep);
            } else {
                if report {
                    unsafe { *(*ent).content = 0 };
                }
                return None;
            }
        }
        Some(out)
    }

    /// An ATTLIST default value as libxml2 2.9.14's `xmlParseAttValue` gives
    /// it in the DTD (xmlParseAttValueComplex, not normalized): character
    /// and predefined references decoded (`&` kept as `&#38;` unless
    /// entities are substituted), tabs and line ends as spaces, and a
    /// general entity's text decoded in place under `XML_PARSE_NOENT`, else
    /// kept as `&name;` (an undeclared one is dropped). With `report` the
    /// entity errors are raised, `vpos` being the value's offset in the
    /// document, and entities are marked checked; without it the value is
    /// only computed.
    fn decode_attlist_default(&mut self, v: &[u8], vpos: Option<usize>, report: bool) -> Vec<u8> {
        let noent = (self.options & XML_PARSE_NOENT) != 0;
        let mut out = Vec::with_capacity(v.len());
        let mut i = 0usize;
        while i < v.len() {
            if v[i] == b'&' {
                if let Some(semi) = v[i + 1..].iter().position(|&c| c == b';') {
                    let name = &v[i + 1..i + 1 + semi];
                    let is_char_or_predef = name.starts_with(b"#")
                        || matches!(name, b"amp" | b"lt" | b"gt" | b"quot" | b"apos");
                    if !is_char_or_predef {
                        let after = i + semi + 2;
                        let pos = vpos.map(|p| p + after);
                        i = after;
                        let ent = self.lookup_general_entity(name);
                        if ent.is_null() {
                            if report {
                                self.raise_undeclared_entity_at(name, pos);
                            }
                            continue;
                        }
                        let pos_or_now = pos.unwrap_or_else(|| self.tokenizer.current_pos().2);
                        if report {
                            let _ = self.attr_entity_ref_checks(ent, name, pos_or_now);
                        }
                        let (etype, content) = unsafe { ((*ent).etype, (*ent).content) };
                        let depth = unsafe { (*self.ctxt).depth } + 1;
                        let text = if content.is_null() {
                            None
                        } else {
                            Some(
                                unsafe { core::ffi::CStr::from_ptr(content as *const c_char) }
                                    .to_bytes()
                                    .to_vec(),
                            )
                        };
                        if noent {
                            if let Some(t) =
                                text.filter(|_| etype != XML_INTERNAL_PREDEFINED_ENTITY as c_int)
                            {
                                let rep = self
                                    .decode_entity_refs(&t, depth, pos_or_now, report)
                                    .unwrap_or_default();
                                out.extend(rep.iter().map(|&b| {
                                    if matches!(b, b'\t' | b'\n' | b'\r') {
                                        b' '
                                    } else {
                                        b
                                    }
                                }));
                            }
                        } else {
                            if let Some(t) = text {
                                let flags = unsafe { (*ent).flags };
                                if report && flags & XML_ENT_ATTR_CHECKED_2914 == 0 {
                                    let rep = self.decode_entity_refs(&t, depth, pos_or_now, true);
                                    unsafe { (*ent).flags |= XML_ENT_ATTR_CHECKED_2914 };
                                    if rep.is_none() {
                                        unsafe { *(*ent).content = 0 };
                                    }
                                }
                            }
                            out.push(b'&');
                            out.extend_from_slice(name);
                            out.push(b';');
                        }
                        continue;
                    }
                    out.extend_from_slice(&decode_attr_default(&v[i..i + semi + 2], noent));
                    i += semi + 2;
                    continue;
                }
            }
            let start = i;
            while i < v.len() && v[i] != b'&' {
                i += 1;
            }
            if start == i {
                i += 1;
            }
            out.extend_from_slice(&decode_attr_default(&v[start..i], noent));
        }
        out
    }

    /// Upstream `xmlHandleUndeclaredEntity`: raise the undeclared-entity
    /// diagnostic with the severity the document's DTD state dictates, and
    /// return whether it was FATAL (an attribute-value caller then DROPS the
    /// attribute; `xmlParseReference` aborts the reference).
    ///
    /// Extracted so the attribute-value scanner and `xmlParseReference` share
    /// ONE severity rule: [WFC: Entity Declared] is fatal only for a standalone
    /// document or one with neither an external subset nor parameter-entity
    /// references (a non-validating processor need not load those).
    fn raise_undeclared_entity_at(&mut self, name: &[u8], at: Option<usize>) -> bool {
        let (fatal, code, level, domain) = unsafe {
            let c = &*self.ctxt;
            if c.standalone == 1 || (c.hasExternalSubset == 0 && c.hasPErefs == 0) {
                (
                    true,
                    XML_ERR_UNDECLARED_ENTITY,
                    xmlErrorLevel::XML_ERR_FATAL as c_int,
                    XML_FROM_PARSER,
                )
            } else if c.validate != 0 {
                (
                    false,
                    XML_ERR_UNDECLARED_ENTITY,
                    xmlErrorLevel::XML_ERR_ERROR as c_int,
                    crate::libxml2::abi::types::XML_FROM_DTD,
                )
            } else if (c.loadsubset & !crate::libxml2::abi::constants::XML_SKIP_IDS) != 0
                || (c.replaceEntities != 0 && c.options & XML_PARSE_NO_XXE == 0)
            {
                (
                    false,
                    XML_WAR_UNDECLARED_ENTITY,
                    xmlErrorLevel::XML_ERR_ERROR as c_int,
                    XML_FROM_PARSER,
                )
            } else {
                (
                    false,
                    XML_WAR_UNDECLARED_ENTITY,
                    xmlErrorLevel::XML_ERR_WARNING as c_int,
                    XML_FROM_PARSER,
                )
            }
        };
        let msg = format!("Entity '{}' not defined\n", String::from_utf8_lossy(name));
        let str1 = Some(name.to_vec());
        match at {
            Some(pos) => self.raise_error_at(domain, code, level, msg, str1, None, None, 0, pos),
            None => self.raise_error_now(domain, code, level, msg, str1, None, None, 0),
        }
        unsafe {
            (*self.ctxt).valid = 0;
        }
        fatal
    }

    /// Parse a reference (entity or character).
    ///
    /// The tokenizer has already recorded structural errors (no name,
    /// missing ';', invalid charref digits/values) with upstream positions;
    /// this function performs the substitution semantics and raises the
    /// undeclared-entity error (upstream `xmlParseReference`).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with
    ///   valid `sax`/`userData`; `entity` (from the SAX getEntity handler)
    ///   must be NULL or a valid `_xmlEntity` whose `content`, `SystemID`,
    ///   `ExternalID` and `expandedSize` fields are consistent; a loaded
    ///   external-entity input is a valid `_xmlParserInput` freed via
    ///   `xmlFreeInputStream`.
    pub(crate) fn parse_reference(&mut self, data: &[u8]) -> Result<(), ()> {
        if data.len() < 2 {
            // Bare "&" with no name — the tokenizer raised
            // "xmlParseEntityRef: no name".
            return Err(());
        }

        let inner = &data[1..]; // includes ';' when the reference is well-formed

        // Character reference: &#N; / &#xH;
        if inner.starts_with(b"#") {
            let body = &inner[1..];
            let (num, radix) =
                if let Some(h) = body.strip_prefix(b"x").or_else(|| body.strip_prefix(b"X")) {
                    (h, 16)
                } else {
                    (body, 10)
                };
            // Strip a trailing ';' (present only for well-formed refs).
            let digits = if num.ends_with(b";") {
                &num[..num.len() - 1]
            } else {
                num
            };
            let parsed = u32::from_str_radix(&String::from_utf8_lossy(digits), radix).ok();
            match parsed {
                Some(cp) if is_valid_xml_char(cp) => {
                    // UPSTREAM-PARITY: a valid charref dispatches as char
                    // data; the tokenizer already validated the value.
                    if let Some(ch) = char::from_u32(cp) {
                        let mut utf8_buf = [0u8; 4];
                        let encoded = ch.encode_utf8(&mut utf8_buf);
                        self.sax_characters(encoded.as_bytes());
                    }
                    Ok(())
                }
                _ => {
                    // Structural/value errors were already recorded by the
                    // tokenizer; upstream returns without substituting.
                    Err(())
                }
            }
        } else {
            // Entity reference: &name;
            if !inner.ends_with(b";") {
                // "EntityRef: expecting ';'" was already recorded.
                return Err(());
            }
            let name = &inner[..inner.len() - 1];

            // Predefined XML entities are substituted unconditionally.
            let replacement = match name {
                b"amp" => Some(b"&" as &[u8]),
                b"lt" => Some(b"<" as &[u8]),
                b"gt" => Some(b">" as &[u8]),
                b"quot" => Some(b"\"" as &[u8]),
                b"apos" => Some(b"'" as &[u8]),
                _ => None,
            };
            // UPSTREAM-PARITY (parser.c 2.9.14 xmlParseEntityRef +
            // xmlParseReference): without XML_PARSE_OLDSAX a predefined
            // entity is found first and inlined, unless the document is no
            // longer well-formed (`if (!ctxt->wellFormed) return;`), when it
            // expands to nothing. With OLDSAX the SAX getEntity handler is
            // asked first: PHP ext/xml's compat getEntity delivers it itself,
            // to the default handler as `&amp;` or to the character data
            // handler as `&`.
            let unwellformed = self.started_unwellformed || unsafe { (*self.ctxt).wellFormed } == 0;
            let oldsax = (self.options & crate::libxml2::abi::types::XML_PARSE_OLDSAX) != 0;
            if let Some(replacement) = replacement {
                if !oldsax
                    || self.probe
                    || self.is_sax_disabled()
                    || self.below_delivery_boundary()
                    || unsafe { (*(*self.ctxt).sax).getEntity.is_none() }
                {
                    if !unwellformed {
                        self.sax_characters(replacement);
                    }
                    return Ok(());
                }
                let name_cstr = Self::vec_to_cstr_null(name);
                unsafe {
                    let sax = &*(*self.ctxt).sax;
                    let ent = SaxDispatcher::get_entity(sax, (*self.ctxt).userData, name_cstr);
                    if !name_cstr.is_null() {
                        crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
                    }
                    // `if ((ctxt->wellFormed == 1) && (ent == NULL) && OLDSAX)
                    // ent = xmlGetPredefinedEntity(name);` then inlined.
                    if !unwellformed && ent.is_null() {
                        self.sax_characters(replacement);
                    } else if !unwellformed {
                        let content = (*ent).content;
                        if !content.is_null() {
                            let text = std::ffi::CStr::from_ptr(content as *const c_char)
                                .to_bytes()
                                .to_vec();
                            self.sax_characters(&text);
                        }
                    }
                }
                return Ok(());
            }

            // Resolve the declared entity through the SAX getEntity handler.
            let entity = if self.probe {
                // Incremental probe: resolve entities side-effect-free. PHP's
                // expat-compat getEntity has user-visible side effects (it
                // feeds the raw "&name;" text to the default handler), which
                // must not fire during a probe — the completing parse
                // dispatches it.
                let name_cstr = Self::vec_to_cstr_null(name);
                unsafe {
                    let found = {
                        let pre =
                            crate::libxml2::abi::exports_misc::xmlGetPredefinedEntity(name_cstr);
                        if pre.is_null() {
                            crate::libxml2::xml::tree::get_doc_entity((*self.ctxt).myDoc, name_cstr)
                        } else {
                            pre
                        }
                    };
                    // The lookup only reads the transient name (Phase 16 ASan
                    // fuzz fix: leaked one buffer per entity reference during
                    // incremental probes).
                    if !name_cstr.is_null() {
                        crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
                    }
                    found
                }
            } else if unsafe {
                (*self.ctxt).disableSAX < 2 && (*self.ctxt).instate != XML_PARSER_EOF
            } {
                // UPSTREAM-PARITY (libxml2 2.9.14 xmlParseEntityRef): the
                // entity is asked of sax->getEntity even after a fatal error
                // has set disableSAX, so a second reference to an entity
                // whose content failed to parse finds it (no "not defined");
                // only a stopped parser (EOF) skips the lookup.
                let name_cstr = Self::vec_to_cstr_null(name);
                unsafe {
                    let sax = &*(*self.ctxt).sax;
                    let ctx = (*self.ctxt).userData;
                    // Upstream `xmlLookupGeneralEntity` consults the DOCUMENT's
                    // entity table as well as `sax->getEntity`. A consumer that
                    // installs NO `getEntity` (a plain SAX2 recorder) must still
                    // see entities declared in the document / SAX-compat
                    // registry — otherwise every such reference resolves as
                    // UNDECLARED. When a handler IS installed it stays first:
                    // its side effects (PHP expat-compat stops the parser for an
                    // external entity) are part of the established contract, so
                    // the document lookup is a fallback here, not a reordering.
                    let ent = if sax.getEntity.is_none() {
                        crate::libxml2::xml::tree::get_doc_entity((*self.ctxt).myDoc, name_cstr)
                    } else {
                        SaxDispatcher::get_entity(sax, ctx, name_cstr)
                    };
                    // getEntity dispatch is synchronous; the name is only
                    // needed for the call (Phase 16 ASan fuzz fix).
                    if !name_cstr.is_null() {
                        crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
                    }
                    ent
                }
            } else {
                ptr::null_mut()
            };

            if entity.is_null() {
                // UPSTREAM-PARITY (parser.c xmlHandleUndeclaredEntity +
                // the ent==NULL continuation of xmlParseReference): the
                // severity of an undeclared entity reference depends on the
                // document's DTD state.
                //
                // [WFC: Entity Declared] makes the reference FATAL only for a
                // standalone document or one with neither an external subset
                // nor parameter-entity references: a non-validating processor
                // is not obligated to load declarations from external subsets
                // or external parameter entities, so it must not abort on
                // references that those unloaded declarations might define.
                // With XML_PARSE_DTDVALID the [VC: Entity Declared] validity
                // error is raised instead; otherwise the reference is a
                // non-fatal XML_WAR_UNDECLARED_ENTITY error/warning and
                // parsing continues — PHP's expat-compat parser observes the
                // document's remaining content after an undeclared reference
                // (xml004/xml_closures_001).
                //
                // The C input is live at the raise (php_libxml_ctx_error
                // prints `input->line`); with SAX disabled no event has
                // synced it since the last construct.
                if !self.probe {
                    self.sync_input_position();
                }
                let fatal = unsafe {
                    let c = &*self.ctxt;
                    c.standalone == 1 || (c.hasExternalSubset == 0 && c.hasPErefs == 0)
                };
                let msg = format!("Entity '{}' not defined\n", String::from_utf8_lossy(name));
                if fatal {
                    self.raise_error_now(
                        XML_FROM_PARSER,
                        XML_ERR_UNDECLARED_ENTITY,
                        xmlErrorLevel::XML_ERR_FATAL as c_int,
                        msg,
                        Some(name.to_vec()),
                        None,
                        None,
                        0,
                    );
                    if !self.is_recovery() {
                        return Err(());
                    }
                } else {
                    let (code, level, domain) = unsafe {
                        let c = &*self.ctxt;
                        if c.validate != 0 {
                            // [VC: Entity Declared] — validity error, level
                            // XML_ERR_ERROR, domain XML_FROM_DTD (upstream
                            // xmlValidityError). Non-fatal; parsing continues.
                            (
                                XML_ERR_UNDECLARED_ENTITY,
                                xmlErrorLevel::XML_ERR_ERROR as c_int,
                                XML_FROM_DTD,
                            )
                        } else if (c.loadsubset & !crate::libxml2::abi::constants::XML_SKIP_IDS
                            != 0)
                            || (c.replaceEntities != 0 && c.options & XML_PARSE_NO_XXE == 0)
                        {
                            // xmlErrMsgStr: non-fatal error (XML_ERR_ERROR)
                            // when the external subset is loaded or entity
                            // substitution was requested without NO_XXE.
                            (
                                XML_WAR_UNDECLARED_ENTITY,
                                xmlErrorLevel::XML_ERR_ERROR as c_int,
                                XML_FROM_PARSER,
                            )
                        } else {
                            // xmlWarningMsg: plain warning.
                            (
                                XML_WAR_UNDECLARED_ENTITY,
                                xmlErrorLevel::XML_ERR_WARNING as c_int,
                                XML_FROM_PARSER,
                            )
                        }
                    };
                    self.raise_error_now(
                        domain,
                        code,
                        level,
                        msg,
                        Some(name.to_vec()),
                        None,
                        None,
                        0,
                    );
                }
                unsafe {
                    (*self.ctxt).valid = 0;
                }
                // UPSTREAM-PARITY (xmlParseReference): an undeclared
                // reference dispatches the SAX reference event only when
                // entities are not substituted (replaceEntities == 0). In
                // recovery mode this builds an entity-ref node without a
                // backing declaration; the expat-compat default handler has
                // already seen the raw "&name;" text through getEntity.
                if !self.is_sax_disabled()
                    && !self.probe
                    && unsafe { (*self.ctxt).replaceEntities == 0 }
                {
                    let name_cstr = Self::vec_to_cstr_null(name);
                    unsafe {
                        let sax = &*(*self.ctxt).sax;
                        let ctx = (*self.ctxt).userData;
                        SaxDispatcher::reference(sax, ctx, name_cstr);
                        // reference dispatch is synchronous; the name is only
                        // valid for the callback (Phase 16 ASan fuzz fix).
                        if !name_cstr.is_null() {
                            crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
                        }
                    }
                }
                return Ok(());
            }

            // UPSTREAM-PARITY (parser.c xmlParseReference): an entity-resolving
            // SAX handler may stop the parser while the reference is looked up
            // (PHP expat-compat get_entity fires the external-entity-ref
            // callback for an external general parsed entity; a FALSE return
            // runs xmlStopParser → disableSAX = 2, wellFormed = 0, errNo =
            // XML_ERROR_EXTERNAL_ENTITY_HANDLING). The reference then expands
            // to nothing and no further event fires (SP-14.3.1-4, bug71592).
            //
            // UPSTREAM-PARITY (expat-compat mode): a context that entered the
            // parse already not-well-formed (PHP zeroes ctxt->wellFormed at
            // create) never re-parses resolved entity content upstream — the
            // expat-compat get_entity side effects are the only delivery, so
            // substituting here too would duplicate the content
            // (bug30875/gh14834).
            if self.started_unwellformed || unsafe { (*self.ctxt).wellFormed } == 0 {
                return Ok(());
            }

            if (self.options & XML_PARSE_NOENT) != 0 {
                // UPSTREAM-PARITY (parser.c xmlParseReference): the first-
                // parse phase runs only for internal general entities or,
                // for EXTERNAL general parsed entities, when the load is
                // allowed — `(ent->etype == XML_INTERNAL_GENERAL_ENTITY) ||
                // (!(ctxt->options & XML_PARSE_NO_XXE) &&
                //  (ctxt->replaceEntities || ctxt->validate))`. Under
                // LIBXML_NO_XXE an external entity is neither loaded nor
                // substituted and its reference expands to NOTHING — no
                // entity-loader call, no "failed to load" I/O warning
                // (ext/simplexml + ext/dom xml_parsing_LIBXML_NO_XXE).
                let is_external =
                    unsafe { (*entity).etype } == XML_EXTERNAL_GENERAL_PARSED_ENTITY as c_int;
                let may_load_external = (self.options & XML_PARSE_NO_XXE) == 0;
                if !is_external || may_load_external {
                    // Whether this reference runs the entity's first parse.
                    let first_parse = unsafe { (*entity).flags } & 1 == 0;
                    self.parse_entity_content(entity, None)?;
                    // UPSTREAM-PARITY (xmlParseReference): "We also check for
                    // amplification if entities aren't substituted. They might
                    // be expanded later." — unconditional, no XML_PARSE_HUGE
                    // bypass.
                    // consumed = the document position after the reference.
                    let (_, _, dpos) = self.tokenizer.current_pos();
                    if self.parser_entity_check(
                        unsafe { (*entity).expandedSize },
                        ptr::null_mut(),
                        dpos as c_ulong,
                    ) {
                        return Err(());
                    }
                    // An internal entity's parsed nodes are substituted as
                    // xmlParseReference does when a tree is being built
                    // (not for the reader, whose own walk expands them).
                    const XML_PARSE_READER: c_int = 5;
                    if !is_external
                        && !self.probe
                        && self.sax_suppress_until == 0
                        && unsafe { (*self.ctxt).parseMode } != XML_PARSE_READER
                        && unsafe {
                            crate::libxml2::abi::exports_parserint::substitute_entity_children(
                                self.ctxt, entity,
                            )
                        }
                    {
                        return Ok(());
                    }
                    // UPSTREAM-PARITY (xmlParseReference, 2.9.14): with no
                    // tree, the first parse of an internal entity already
                    // delivered its content to the SAX handler; only later
                    // references (`was_checked`) parse it again.
                    if !is_external
                        && first_parse
                        && !self.probe
                        && unsafe { (*self.ctxt).node }.is_null()
                    {
                        return Ok(());
                    }
                    if !unsafe { (*entity).content }.is_null() {
                        // Re-parse the entity content from a pushed input.
                        let content = unsafe { (*entity).content };
                        let len = unsafe { libc::strlen(content as *const c_char) };
                        let bytes = unsafe { core::slice::from_raw_parts(content, len) };
                        let buf = InputBuffer::from_memory(bytes, None);
                        self.tokenizer.push_input(buf);
                    } else {
                        // External entity with no in-memory content: load it
                        // through the registered loader and re-parse.
                        let loaded = unsafe { load_general_entity(entity, self.ctxt) };
                        let Ok(loaded) = loaded else {
                            self.raise_entity_failed_to_parse(entity);
                            return Ok(());
                        };
                        let Some(bytes) = loaded else {
                            // UPSTREAM-PARITY (xmlCtxtParseEntity): an external
                            // entity that cannot be loaded (e.g. XML_PARSE_NONET
                            // refusing an http URL) fails silently — the reference
                            // simply expands to nothing.
                            return Ok(());
                        };
                        let buf = InputBuffer::from_memory(&bytes, None);
                        self.tokenizer.push_input(buf);
                    }
                }
            } else {
                // UPSTREAM-PARITY (parser.c xmlParseReference): the entity
                // content is parsed by xmlCtxtParseEntity on the first
                // reference, before the reference event fires. Upstream splits
                // on `buildTree = (ctxt->node != NULL)`: with a tree the
                // content populates `ent->children`; with only SAX callbacks
                // nothing accumulates, `ent->children` stays NULL, and every
                // reference re-parses and RE-DISPATCHES the content (the
                // `else if (ent->children == NULL)` arm).
                let sax_only = unsafe { (*self.ctxt).node }.is_null();
                // libxml2 2.9.14 xmlParseReference: an entity an attribute
                // value has checked (`ent->checked != 0`) gets no first
                // parse; with no children, the `was_checked` re-parse runs
                // for its errors alone and builds nothing, so the reference
                // node has no content (DOM textContent leaves it out).
                let checked_unparsed = unsafe {
                    let f = (*entity).flags;
                    f & XML_ENT_ATTR_CHECKED_2914 != 0
                        && f & 1 == 0
                        && (*entity).children.is_null()
                        && !(*entity).content.is_null()
                        && (*entity).etype == XML_INTERNAL_GENERAL_ENTITY as c_int
                };
                if sax_only {
                    self.parse_entity_content_sax(entity)?;
                } else if checked_unparsed {
                    self.reparse_checked_entity(entity)?;
                } else {
                    self.parse_entity_content(entity, None)?;
                }
                // UPSTREAM-PARITY (xmlParseReference): unconditional
                // amplification check (also when not substituting). The
                // accumulation slot is the SCANNING entity's `expandedSize`
                // when this reference is nested inside entity content
                // (upstream `ctxt->input->entity`), and `ctxt->sizeentcopy` at
                // the document level.
                let (_, _, dpos2) = self.tokenizer.current_pos();
                if self.parser_entity_check(
                    unsafe { (*entity).expandedSize },
                    self.entity_slot,
                    dpos2 as c_ulong,
                ) {
                    return Err(());
                }
                // Not substituting: dispatch the reference event.
                if !self.is_sax_disabled() && !self.probe {
                    let name_cstr = Self::vec_to_cstr_null(name);
                    unsafe {
                        let sax = &*(*self.ctxt).sax;
                        let ctx = (*self.ctxt).userData;
                        SaxDispatcher::reference(sax, ctx, name_cstr);
                        // reference dispatch is synchronous; the name is only
                        // valid for the callback (Phase 16 ASan fuzz fix).
                        if !name_cstr.is_null() {
                            crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
                        }
                    }
                }
            }

            Ok(())
        }
    }

    /// UPSTREAM-PARITY (parser.c xmlCtxtParseEntity, first-parse branch):
    /// parse the entity's content into a node list stored in `ent->children`
    /// (`ent->last` updated, each node's parent set to `ent`, document
    /// pointer propagated). Text runs and character references become text
    /// nodes (coalesced); nested general-entity references are resolved
    /// recursively and become entity-ref nodes carrying the referenced entity
    /// (content shared, children = entity), matching xmlNewReference. The
    /// parse is guarded against loops with the XML_ENT_EXPANDING flag and
    /// cached with XML_ENT_PARSED.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; `ent`
    ///   must be non-NULL and a valid `_xmlEntity` whose `flags`, `content`
    ///   and `children` fields are consistent; the function mutates `ent`
    ///   and builds its children node list.
    fn parse_entity_content(
        &mut self,
        ent: *mut _xmlEntity,
        ref_win: Option<(Vec<u8>, usize)>,
    ) -> Result<(), ()> {
        const XML_ENT_PARSED: c_int = 1 << 0;
        const XML_ENT_EXPANDING: c_int = 1 << 3;
        // Owned copy of a LOADED external entity's bytes (the content-NULL
        // branch below); when present the children are parsed from these
        // instead of from ent->content.
        let mut owned_ext: Option<Vec<u8>> = None;
        unsafe {
            if ent.is_null() || ((*ent).flags & XML_ENT_PARSED) != 0 {
                return Ok(());
            }
            if ((*ent).flags & XML_ENT_EXPANDING) != 0 {
                // UPSTREAM-PARITY (parser.c xmlCtxtParseEntity): a reference
                // to an entity that is already being expanded is a loop. The
                // message text is xmlErrString(XML_ERR_ENTITY_LOOP); the
                // legacy "cur input" tail carries the referencing entity
                // content's info + window (HOSTILE-FAILURE F2).
                self.cur_error_tail = Some((1, ref_win));
                // UPSTREAM-PARITY (xmlCtxtVErr frozen-parent position): the
                // oracle attributes the loop error to the END of the
                // top-level reference — the parent input's `col` sits on the
                // trailing ';' (the raw NEXT consume does not bump col). The
                // tokenizer has already consumed the reference, so its
                // position is one past it.
                let (_, _, dpos) = self.tokenizer.current_pos();
                let ref_end = dpos.saturating_sub(1);
                self.raise_error_at(
                    XML_FROM_PARSER,
                    XML_ERR_ENTITY_LOOP,
                    xmlErrorLevel::XML_ERR_FATAL as c_int,
                    "Detected an entity reference loop\n".to_string(),
                    None,
                    None,
                    None,
                    0,
                    ref_end,
                );
                return Err(());
            }
            if (*ent).content.is_null() {
                // EXTERNAL general parsed entity: no in-memory replacement
                // text (internal entities always carry their literal content
                // here). UPSTREAM-PARITY (parser.c xmlNewEntityInputStream +)
                // xmlCtxtParseEntity): when the parse is substituting or
                // validating — `(replaceEntities || validate)` and NOT
                // XML_PARSE_NO_XXE — the entity content is LOADED through the
                // registered resource loader and parsed into ent->children on
                // the first reference. Under XML_PARSE_NOENT the substitution
                // path in parse_reference loads the content itself and
                // re-parses it inline (one loader consult per entity), so this
                // load is the non-NOENT branch only.
                let want_load = (*ent).etype == XML_EXTERNAL_GENERAL_PARSED_ENTITY as c_int
                    && (self.options & XML_PARSE_NOENT) == 0
                    && (self.options & XML_PARSE_NO_XXE) == 0
                    && {
                        let c = &*self.ctxt;
                        c.replaceEntities != 0 || c.validate != 0
                    };
                if want_load {
                    match load_general_entity(ent, self.ctxt) {
                        Ok(b) => owned_ext = b.filter(|b| !b.is_empty()),
                        Err(()) => {
                            (*ent).flags |= XML_ENT_PARSED;
                            self.raise_entity_failed_to_parse(ent);
                            return Ok(());
                        }
                    }
                }
                if owned_ext.is_none() {
                    // Unloaded external entity (plain parse, NO_XXE, or a
                    // failed load): nothing to parse — upstream leaves
                    // ent->children NULL and marks the entity checked.
                    (*ent).flags |= XML_ENT_PARSED;
                    return Ok(());
                }
            }
            let doc = (*ent).doc;
            let bytes: &[u8] = match &owned_ext {
                Some(v) => v.as_slice(),
                None => {
                    let content = (*ent).content;
                    let len = libc::strlen(content as *const c_char);
                    core::slice::from_raw_parts(content, len)
                }
            };
            // Recursive-sum accumulator (upstream xmlCheckEntityInAttValue):
            // starts at the raw content length and adds each nested general
            // entity's expanded size plus the fixed cost.
            let mut expansion_sum: c_ulong = bytes.len() as c_ulong;

            (*ent).flags |= XML_ENT_EXPANDING;

            // UPSTREAM-PARITY (libxml2 2.9.14 parser.c xmlParseReference ->
            // xmlParseBalancedChunkMemoryInternal): content holding markup
            // is parsed as content, so `<!ENTITY e "<b>x</b>">` gives the
            // declaration an element child (PHP's textContent, XPath string
            // values and the entity's childNodes read through it), not a
            // text node of the raw markup.
            // Every internal entity is parsed this way, text-only content
            // too: its line ends are normalized as the parser's input does,
            // and a self-reference (`"x&a;"`) recurses to the depth limit and
            // gives 2.9.14's 21 loop errors.
            if bytes.contains(&b'<') || owned_ext.is_none() {
                let ret = crate::libxml2::abi::exports_parserint::parse_entity_chunk(
                    self.ctxt,
                    doc,
                    bytes,
                    self.options,
                );
                (*ent).flags &= !XML_ENT_EXPANDING;
                (*ent).flags |= XML_ENT_PARSED;
                (*ent).expandedSize = expansion_sum;
                let (_, _, dpos) = self.tokenizer.current_pos();
                let ref_end = dpos.saturating_sub(1);
                let list = match ret {
                    Ok(list) => list,
                    Err(XML_ERR_ENTITY_LOOP) => {
                        // xmlParseReference: the loop is fatal and halts.
                        self.cur_error_tail = Some((1, ref_win));
                        self.raise_error_at(
                            XML_FROM_PARSER,
                            XML_ERR_ENTITY_LOOP,
                            xmlErrorLevel::XML_ERR_FATAL as c_int,
                            "Detected an entity reference loop\n".to_string(),
                            None,
                            None,
                            None,
                            0,
                            ref_end,
                        );
                        return Err(());
                    }
                    Err(XML_WAR_UNDECLARED_ENTITY) => ptr::null_mut(),
                    Err(_) => {
                        // xmlParseReference: the entity is emptied so later
                        // references expand to nothing.
                        let name = std::ffi::CStr::from_ptr((*ent).name as *const c_char)
                            .to_bytes()
                            .to_vec();
                        self.raise_error_at(
                            XML_FROM_PARSER,
                            XML_ERR_UNDECLARED_ENTITY,
                            xmlErrorLevel::XML_ERR_FATAL as c_int,
                            format!(
                                "Entity '{}' failed to parse\n",
                                String::from_utf8_lossy(&name)
                            ),
                            Some(name),
                            None,
                            None,
                            0,
                            ref_end,
                        );
                        if !(*ent).content.is_null() {
                            *(*ent).content = 0;
                        }
                        ptr::null_mut()
                    }
                };
                (*ent).children = list;
                (*ent).last = ptr::null_mut();
                let mut cur = list;
                while !cur.is_null() {
                    (*cur).parent = ent as *mut _xmlNode;
                    if (*cur).doc != doc {
                        crate::libxml2::abi::exports_tree::xmlSetTreeDoc(cur, doc);
                    }
                    (*ent).last = cur;
                    cur = (*cur).next;
                }
                return Ok(());
            }

            let mut head: *mut _xmlNode = ptr::null_mut();
            let mut last: *mut _xmlNode = ptr::null_mut();
            let mut pending: Vec<u8> = Vec::new();

            macro_rules! flush_text {
                () => {
                    if !pending.is_empty() {
                        // UPSTREAM-PARITY (SAX2.c xmlSAX2TextNode): short text
                        // runs are stored inline in the node struct when
                        // XML_PARSE_COMPACT is set — the oracle's --debug shows
                        // `TEXT compact` for the entity's parsed content.
                        let len = pending.len();
                        let node = if (self.options & XML_PARSE_COMPACT) != 0 && len < 16 {
                            let n =
                                crate::libxml2::abi::allocator::xmlMallocZero(core::mem::size_of::<
                                    _xmlNode,
                                >()) as *mut _xmlNode;
                            if !n.is_null() {
                                (*n).type_ = XML_TEXT_NODE as c_int;
                                (*n).name = crate::libxml2::xml::string::xml_strdup(
                                    b"text\0".as_ptr() as *const xmlChar,
                                );
                                let inline =
                                    std::ptr::addr_of_mut!((*n).properties) as *mut xmlChar;
                                ptr::copy_nonoverlapping(pending.as_ptr(), inline, len);
                                *inline.add(len) = 0;
                                (*n).content = inline;
                                crate::libxml2::abi::data_globals::register_node_hook(n);
                            }
                            n
                        } else {
                            let mut nul = pending.clone();
                            nul.push(0);
                            crate::libxml2::xml::tree::new_text(nul.as_ptr() as *const xmlChar)
                        };
                        if !node.is_null() {
                            (*node).doc = doc;
                            // UPSTREAM-PARITY (libxml2 2.9.14): an internal
                            // entity's content is parsed by a chunk context
                            // without line numbers, so its nodes carry line 0;
                            // a loaded external entity's stream starts at 1.
                            (*node).line = u16::from(owned_ext.is_some());
                            if last.is_null() {
                                head = node;
                            } else {
                                (*last).next = node;
                                (*node).prev = last;
                            }
                            last = node;
                        }
                        pending.clear();
                    }
                };
            }

            let mut i = 0usize;
            while i < bytes.len() {
                if bytes[i] == b'&' {
                    if let Some(semi_rel) = bytes[i + 1..].iter().position(|&b| b == b';') {
                        let inner = &bytes[i + 1..i + 1 + semi_rel];
                        if inner.starts_with(b"#") {
                            // Numeric character reference: decoded into text.
                            let mut digits = &inner[1..];
                            let radix = if digits
                                .strip_prefix(b"x")
                                .or_else(|| digits.strip_prefix(b"X"))
                                .is_some()
                            {
                                digits = &digits[1..];
                                16
                            } else {
                                10
                            };
                            if let Ok(cp) =
                                u32::from_str_radix(&String::from_utf8_lossy(digits), radix)
                            {
                                if let Some(ch) = char::from_u32(cp) {
                                    let mut buf4 = [0u8; 4];
                                    pending.extend_from_slice(ch.encode_utf8(&mut buf4).as_bytes());
                                }
                            }
                        } else {
                            // Named reference.
                            let replacement = match inner {
                                b"amp" => Some(b"&" as &[u8]),
                                b"lt" => Some(b"<" as &[u8]),
                                b"gt" => Some(b">" as &[u8]),
                                b"quot" => Some(b"\"" as &[u8]),
                                b"apos" => Some(b"'" as &[u8]),
                                _ => None,
                            };
                            if let Some(rep) = replacement {
                                pending.extend_from_slice(rep);
                            } else {
                                // General entity: resolve, recurse, and emit an
                                // entity-ref node carrying the entity.
                                let name_cstr = Self::vec_to_cstr_null(inner);
                                let ent2 = if self.probe {
                                    // Side-effect-free probe resolution (the
                                    // compat getEntity feeds the default
                                    // handler — must not fire in probes).
                                    let pre =
                                        crate::libxml2::abi::exports_misc::xmlGetPredefinedEntity(
                                            name_cstr,
                                        );
                                    if pre.is_null() {
                                        crate::libxml2::xml::tree::get_doc_entity(
                                            (*self.ctxt).myDoc,
                                            name_cstr,
                                        )
                                    } else {
                                        pre
                                    }
                                } else if !self.is_sax_disabled() {
                                    let sax = &*(*self.ctxt).sax;
                                    let ctx = (*self.ctxt).userData;
                                    SaxDispatcher::get_entity(sax, ctx, name_cstr)
                                } else {
                                    ptr::null_mut()
                                };
                                // NOTE: name_cstr must NOT be freed before the
                                // entity-ref node duplicates it (xml_strdup at
                                // the node-name assignment) — an early free
                                // made xml_strdup copy from a freed block the
                                // allocator had already reissued (an
                                // overlapping copy_nonoverlapping UB panic in
                                // the php gh12223 simplexml gate). It IS freed
                                // on every path past the strdup (incl. the
                                // early Err returns below — ASan fuzz: a
                                // recursive parse_entity_content error leaked
                                // the reference name).
                                if !ent2.is_null() {
                                    // Window for a possible loop raise: the
                                    // referencing entity's content at the
                                    // reference position (upstream's current
                                    // input at the raise; HOSTILE-FAILURE F2).
                                    let ref_win = if (*ent).content.is_null() {
                                        None
                                    } else {
                                        let clen = libc::strlen((*ent).content as *const c_char);
                                        let cdata =
                                            core::slice::from_raw_parts((*ent).content, clen);
                                        let at = (i + semi_rel + 2).min(clen);
                                        crate::libxml2::xml::parser::tokenizer::window_at_data(
                                            cdata, at,
                                        )
                                    };
                                    if self.parse_entity_content(ent2, ref_win).is_err() {
                                        if !name_cstr.is_null() {
                                            crate::libxml2::abi::allocator::xmlFreeImpl(
                                                name_cstr as *mut c_void,
                                            );
                                        }
                                        return Err(());
                                    }
                                    // UPSTREAM-PARITY (parser.c xmlParseReference):
                                    // every general-entity reference is subject to
                                    // the amplification check; the accumulation
                                    // target is the scanning entity's slot and
                                    // consumed is the position after the reference.
                                    let after = i + semi_rel + 2;
                                    if self.parser_entity_check(
                                        (*ent2).expandedSize,
                                        &mut (*ent).expandedSize,
                                        after as c_ulong,
                                    ) {
                                        if !name_cstr.is_null() {
                                            crate::libxml2::abi::allocator::xmlFreeImpl(
                                                name_cstr as *mut c_void,
                                            );
                                        }
                                        return Err(());
                                    }
                                    // Recursive-sum contribution (upstream
                                    // xmlCheckEntityInAttValue accumulation).
                                    expansion_sum = expansion_sum
                                        .saturating_add((*ent2).expandedSize)
                                        .saturating_add(20);
                                    flush_text!();
                                    let node = crate::libxml2::abi::allocator::xmlMallocZero(
                                        core::mem::size_of::<_xmlNode>(),
                                    )
                                        as *mut _xmlNode;
                                    if !node.is_null() {
                                        (*node).type_ = XML_ENTITY_REF_NODE as c_int;
                                        (*node).name =
                                            crate::libxml2::xml::string::xml_strdup(name_cstr);
                                        (*node).doc = doc;
                                        (*node).content = (*ent2).content;
                                        (*node).children = ent2 as *mut _xmlNode;
                                        (*node).last = ent2 as *mut _xmlNode;
                                        if last.is_null() {
                                            head = node;
                                        } else {
                                            (*last).next = node;
                                            (*node).prev = last;
                                        }
                                        last = node;
                                    }
                                }
                                // The reference name is released once, after its
                                // last use (the node-name xml_strdup above) — this
                                // covers the unresolved-entity arm too (Phase 16
                                // ASan fuzz fix).
                                if !name_cstr.is_null() {
                                    crate::libxml2::abi::allocator::xmlFreeImpl(
                                        name_cstr as *mut c_void,
                                    );
                                }
                            }
                        }
                        i += semi_rel + 2;
                        continue;
                    }
                    // A '&' with NO ';' remaining in the content: there is
                    // no reference to resolve. Upstream rejects a bare '&'
                    // in entity VALUES at declaration time ("EntityValue:
                    // '&' forbidden..."), so content like this only arises
                    // from malformed DTDs; treat the byte as literal text so
                    // the scan ALWAYS progresses (ASan fuzz timeout: the
                    // copy loop below stops at '&', so a trailing/bare '&'
                    // stalled the whole parse forever).
                    pending.push(b'&');
                    i += 1;
                    continue;
                }
                let start = i;
                while i < bytes.len() && bytes[i] != b'&' {
                    i += 1;
                }
                if i > start {
                    pending.extend_from_slice(&bytes[start..i]);
                }
            }
            flush_text!();

            (*ent).flags &= !XML_ENT_EXPANDING;
            (*ent).flags |= XML_ENT_PARSED;

            // UPSTREAM-PARITY (parser.c): the entity's expanded size is the
            // recursive sum of its content plus every nested general-entity
            // reference's expanded size plus the fixed cost — the value
            // xmlParserEntityCheck compares against the amplification bound.
            (*ent).expandedSize = expansion_sum;

            (*ent).children = head;
            (*ent).last = last;
            let mut cur = head;
            while !cur.is_null() {
                (*cur).parent = ent as *mut _xmlNode;
                if (*cur).doc != doc {
                    // UPSTREAM-PARITY: xmlSetTreeDoc on the parsed list.
                    crate::libxml2::abi::exports_tree::xmlSetTreeDoc(cur, doc);
                }
                cur = (*cur).next;
            }
        }
        Ok(())
    }

    /// UPSTREAM-PARITY (parser.c xmlCtxtParseEntity, the SAX half): parse the
    /// entity's replacement text with the entity input PUSHED, dispatching SAX
    /// events while `ctxt->input` sits inside the entity buffer, then pop it.
    ///
    /// This is the `buildTree == 0` branch — `ctxt->node == NULL`, a SAX-only
    /// consumer. Upstream decides the branch with `buildTree = (ctxt->node !=
    /// NULL)`: when a tree is being built the start-tag/resolvers build
    /// `ent->children`; with only SAX callbacks nothing accumulates, so
    /// `ent->children` stays NULL and upstream's `else if (ent->children ==
    /// NULL) xmlCtxtParseEntity(ctxt, ent)` re-parses and re-dispatches the
    /// content on EVERY reference. That is why this method is entered afresh
    /// each time rather than cached behind `XML_ENT_PARSED`.
    ///
    /// The event order is upstream's exactly: the content events fire while the
    /// cursor is inside the entity input, and the `reference` event fires
    /// afterwards, back at the document position (the caller does that).
    ///
    /// Safety: `ent` must be a live `_xmlEntity` whose `flags`/`content` fields
    /// are consistent.
    fn parse_entity_content_sax(&mut self, ent: *mut _xmlEntity) -> Result<(), ()> {
        const XML_ENT_PARSED: c_int = 1 << 0;
        const XML_ENT_CHECKED: c_int = 1 << 1;
        const XML_ENT_EXPANDING: c_int = 1 << 3;

        unsafe {
            if ent.is_null() {
                return Ok(());
            }
            if ((*ent).flags & XML_ENT_EXPANDING) != 0 {
                self.cur_error_tail = Some((1, None));
                self.raise_error_now(
                    XML_FROM_PARSER,
                    XML_ERR_ENTITY_LOOP,
                    xmlErrorLevel::XML_ERR_FATAL as c_int,
                    "Detected an entity reference loop\n".to_string(),
                    None,
                    None,
                    None,
                    0,
                );
                return Err(());
            }
        }

        // Resolve the replacement text. An internal entity always carries its
        // literal content; an EXTERNAL general parsed entity is loaded only on
        // the same gate `parse_entity_content` uses — which is also upstream's
        // gate for calling xmlCtxtParseEntity at all
        // (`(etype == INTERNAL) || (!NO_XXE && (replaceEntities || validate))`).
        let mut owned: Option<Vec<u8>> = None;
        unsafe {
            if (*ent).content.is_null() {
                let want_load = (*ent).etype == XML_EXTERNAL_GENERAL_PARSED_ENTITY as c_int
                    && (self.options & XML_PARSE_NOENT) == 0
                    && (self.options & XML_PARSE_NO_XXE) == 0
                    && {
                        let c = &*self.ctxt;
                        c.replaceEntities != 0 || c.validate != 0
                    };
                if !want_load {
                    (*ent).flags |= XML_ENT_PARSED;
                    return Ok(());
                }
                match load_general_entity(ent, self.ctxt) {
                    Ok(b) => owned = b.filter(|b| !b.is_empty()),
                    Err(()) => {
                        (*ent).flags |= XML_ENT_PARSED;
                        self.raise_entity_failed_to_parse(ent);
                        return Ok(());
                    }
                }
                if owned.is_none() {
                    // Unloadable external entity: nothing to parse, exactly as
                    // in the tree path.
                    (*ent).flags |= XML_ENT_PARSED;
                    return Ok(());
                }
            }
        }
        let bytes: &[u8] = match &owned {
            Some(v) => v.as_slice(),
            None => unsafe {
                let content = (*ent).content;
                let len = libc::strlen(content as *const c_char);
                core::slice::from_raw_parts(content, len)
            },
        };

        // Push the entity input, SEALED: it is a bounded input (upstream's
        // `xmlParseContentInternal` stops at `input->cur >= input->end`), so a
        // construct may never read into the referencing document.
        self.tokenizer
            .push_input(InputBuffer::from_memory(bytes, None));
        let saved_barrier = self.tokenizer.input_mut().seal();
        let entity_input = unsafe { self.enter_entity_input(ent) };
        unsafe {
            (*ent).flags |= XML_ENT_EXPANDING;
        }
        let saved_slot = self.entity_slot;
        self.entity_slot = unsafe { core::ptr::addr_of_mut!((*ent).expandedSize) };

        let result = self.entity_content_loop();

        self.entity_slot = saved_slot;
        unsafe {
            (*ent).flags &= !XML_ENT_EXPANDING;
            // Upstream xmlCtxtParseEntity's size accounting: `consumed` is the
            // whole bounded entity input, added once (xmlSaturatedAdd, guarded
            // by XML_ENT_CHECKED).
            let consumed = self.tokenizer.input().current_ref().len() as c_ulong;
            if ((*ent).flags & XML_ENT_CHECKED) == 0 {
                (*ent).expandedSize = (*ent).expandedSize.saturating_add(consumed);
            }
            (*ent).flags |= XML_ENT_PARSED | XML_ENT_CHECKED;
        }
        unsafe {
            self.exit_entity_input(entity_input.0, entity_input.1);
        }
        self.tokenizer.input_mut().unseal(saved_barrier);
        let _ = self.tokenizer.pop_input();
        result
    }

    /// Drain every input that `parse_reference`'s `XML_PARSE_NOENT` substitution
    /// path pushed on top of the base document (upstream `xmlCtxtPushInput`,
    /// popped by upstream's content loop).
    ///
    /// The recursive parser drains them from its own content loop, which reads
    /// the CURRENT input; the persistent driver's scanners are bound to the base
    /// document (`push_bounds` / `abs_byte`), so the driver consumes such an
    /// input through this helper instead of stepping on it.
    pub(crate) fn drain_pushed_entity_inputs(&mut self) -> Result<(), ()> {
        while self.tokenizer.input().depth() > 1 {
            let saved_barrier = self.tokenizer.input_mut().seal();
            let result = self.entity_content_loop();
            self.tokenizer.input_mut().unseal(saved_barrier);
            let _ = self.tokenizer.pop_input();
            result?;
        }
        Ok(())
    }

    /// The content loop of an entity sub-parse — upstream
    /// `xmlParseContentInternal`, whose condition is
    /// `cur < input->end && !PARSER_STOPPED` over the PUSHED entity input.
    ///
    /// Each item reuses the recursive parser's own machinery
    /// ([`Self::parse_element_start`] + [`Self::parse_element_from_open`] for a
    /// nested element, `sax_*` for the leaf constructs, [`Self::parse_reference`]
    /// for a nested reference) so entity content and document content are the
    /// same grammar. The input is sealed, so running out of bytes is the end of
    /// the sub-parse rather than the referencing document.
    fn entity_content_loop(&mut self) -> Result<(), ()> {
        loop {
            if self
                .tokenizer()
                .input()
                .current_ref()
                .remaining()
                .is_empty()
            {
                return Ok(());
            }
            // Upstream `xmlParseContentInternal` breaks the content loop when an
            // end tag would close the synthetic `#root`, WITHOUT consuming it;
            // `xmlCtxtParseContentInternal` then reports the leftover input.
            if self
                .tokenizer()
                .input()
                .current_ref()
                .remaining()
                .starts_with(b"</")
            {
                unsafe { self.publish_input_window() };
                return self.entity_not_well_balanced();
            }
            // The window must be refreshed before any callback the item
            // dispatches: a handler reads `ctxt->input`, which must be the
            // ENTITY input at that point (upstream publishes the same).
            unsafe { self.publish_input_window() };
            // An entity's content is parsed with xmlParseContent.
            self.tokenizer().set_in_content(true);
            let next = self.tokenizer().next_token_raw();
            self.raise_pending_errors();
            // The token advanced the entity cursor; refresh again so a
            // diagnostic an item raises is attributed to the position the
            // oracle reports (the reference's trailing `;`), not to wherever
            // the previous item left the published window.
            unsafe { self.publish_input_window() };
            if unsafe { (*self.ctxt).disableSAX } != 0 {
                // `PARSER_STOPPED`: a fatal error or xmlStopParser ended the
                // sub-parse (upstream's loop condition).
                return Ok(());
            }
            match next {
                XmlToken::StartTag {
                    name,
                    attributes,
                    attr_end,
                    attr_start,
                    end_pos,
                    empty,
                    unterminated,
                } => {
                    if unterminated {
                        // The entity input ended inside the start tag; the
                        // tokenizer already recorded the diagnostic.
                        return Err(());
                    }
                    let open = self.parse_element_start(
                        name, attributes, attr_end, attr_start, end_pos, empty,
                    )?;
                    self.parse_element_from_open(open)?;
                }
                XmlToken::EndTag { .. } => {
                    // Unreachable for a token start (the pre-token `</` check
                    // catches the loop-closing end tag without consuming it),
                    // but any other end-tag token still ends the sub-parse the
                    // same way upstream does.
                    return self.entity_not_well_balanced();
                }
                XmlToken::Characters(text) => self.sax_characters_text(&text),
                XmlToken::Comment { data, .. } => self.sax_comment(&data),
                XmlToken::ProcessingInstruction { target, data, .. } => self.sax_pi(&target, &data),
                XmlToken::Cdata { data, .. } => self.sax_cdata(&data),
                XmlToken::Reference(data) => self.parse_reference(&data)?,
                XmlToken::Eof => return Ok(()),
                _ => {
                    if !self.is_recovery() {
                        self.set_error(
                            XML_ERR_INTERNAL_ERROR,
                            "Unexpected token in entity content",
                        );
                        return Err(());
                    }
                }
            }
        }
    }

    /// `xmlFatalErr(ctxt, XML_ERR_NOT_WELL_BALANCED, NULL)` — the diagnostic
    /// `xmlCtxtParseContentInternal` raises when the content loop stopped
    /// before the entity input was exhausted.
    fn entity_not_well_balanced(&mut self) -> Result<(), ()> {
        self.raise_error_now(
            XML_FROM_PARSER,
            crate::libxml2::abi::types::XML_ERR_NOT_WELL_BALANCED,
            xmlErrorLevel::XML_ERR_FATAL as c_int,
            "chunk is not well balanced\n".to_string(),
            None,
            None,
            None,
            0,
        );
        Err(())
    }

    /// Register the pushed entity input in the ABI input table at the stack's
    /// TOP index: `inputTab[depth-1]` is a fresh `_xmlParserInput` over the
    /// entity buffer, `inputNr` becomes `depth` (upstream `xmlCtxtPushInput`)
    /// and `ctxt->input` points at it, so every callback that dereferences
    /// `input->cur`/`input->line`/`input->col` sees the ENTITY's position while
    /// the content is parsed — and a NESTED entity sees its own input, not the
    /// document's.
    ///
    /// Returns `(index, input)` for [`Self::exit_entity_input`], or
    /// `(0, NULL)` when the ABI table is unavailable.
    unsafe fn enter_entity_input(&mut self, ent: *mut _xmlEntity) -> (usize, *mut _xmlParserInput) {
        unsafe {
            self.ensure_input_window();
            let ctxt = &mut *self.ctxt;
            if ctxt.inputTab.is_null() {
                return (0, ptr::null_mut());
            }
            // The entity input was pushed already, so the stack depth is the
            // table index one past the end.
            let depth = self.tokenizer.input().depth();
            let index = depth - 1;
            if (ctxt.inputMax as usize) < depth {
                // `setup_parser_input` allocates room for four inputs, so this
                // is unreachable in practice; grow defensively rather than
                // write out of bounds.
                let new_max = depth.next_power_of_two().max(4);
                let tab = crate::libxml2::abi::allocator::xmlMallocImpl(
                    new_max * core::mem::size_of::<*mut _xmlParserInput>(),
                ) as *mut *mut _xmlParserInput;
                if tab.is_null() {
                    return (0, ptr::null_mut());
                }
                ptr::write_bytes(tab, 0, new_max);
                for i in 0..(ctxt.inputMax.max(0) as usize) {
                    *tab.add(i) = *ctxt.inputTab.add(i);
                }
                crate::libxml2::abi::allocator::xmlFreeImpl(ctxt.inputTab as *mut c_void);
                ctxt.inputTab = tab;
                ctxt.inputMax = new_max as c_int;
            }
            let obj = crate::libxml2::xml::parser::helpers::alloc_parser_input(
                self.tokenizer.input().current_ref(),
                None,
            );
            if obj.is_null() {
                return (0, ptr::null_mut());
            }
            (*obj).entity = ent;
            *ctxt.inputTab.add(index) = obj;
            ctxt.inputNr = depth as c_int;
            ctxt.input = obj;
            (index, obj)
        }
    }

    /// Undo [`Self::enter_entity_input`]: drop the entity input from the ABI
    /// table, restore `inputNr`/`input` to the enclosing input, and release the
    /// temporary `_xmlParserInput` (the backing bytes belong to the input
    /// stack).
    unsafe fn exit_entity_input(&mut self, index: usize, obj: *mut _xmlParserInput) {
        unsafe {
            let ctxt = &mut *self.ctxt;
            if !ctxt.inputTab.is_null() {
                *ctxt.inputTab.add(index) = ptr::null_mut();
                if index > 0 {
                    ctxt.input = *ctxt.inputTab.add(index - 1);
                    ctxt.inputNr = index as c_int;
                }
            }
            if !obj.is_null() {
                crate::libxml2::xml::parser::helpers::free_parser_input(obj);
            }
        }
    }

    // ─────────────────────────────────────────────────────────────────────
    // Epilog parsing
    // ─────────────────────────────────────────────────────────────────────────

    /// Parse the epilog: misc (comments, PIs, whitespace) after the root element.
    fn parse_epilog(&mut self) -> Result<(), ()> {
        loop {
            // Stray text after the root is not decoded (xmlParseMisc).
            self.tokenizer.set_in_content(false);
            let token = self.tokenizer.next_token();
            match token {
                XmlToken::Eof => {
                    return Ok(());
                }
                XmlToken::Comment { data, unterminated } => {
                    if unterminated && (self.probe || self.partial_delivery) {
                        // See parse_prolog's Comment arm (SP-14.3.1-8).
                        self.set_truncated();
                        return Err(());
                    }
                    self.sax_comment(&data);
                }
                XmlToken::ProcessingInstruction {
                    target,
                    data,
                    unterminated,
                    ..
                } => {
                    // See parse_prolog's PI arm (KEY-3): pause in probes.
                    if unterminated && (self.probe || self.partial_delivery) {
                        self.set_truncated();
                        return Err(());
                    }
                    self.sax_pi(&target, &data);
                }
                XmlToken::Characters(text) => {
                    // Only whitespace is allowed in the epilog
                    if !self.text_is_whitespace_only(&text) {
                        self.set_error(
                            XML_ERR_DOCUMENT_END,
                            "Non-whitespace characters after root element",
                        );
                        if !self.is_recovery() {
                            return Err(());
                        }
                    }
                }
                _ => {
                    // Unexpected token in epilog
                    self.set_error(
                        XML_ERR_EXTRA_CONTENT,
                        "Unexpected content after root element",
                    );
                    if !self.is_recovery() {
                        return Err(());
                    }
                }
            }
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // SAX dispatch helpers
    // ─────────────────────────────────────────────────────────────────────────

    /// Return whether SAX delivery is disabled entirely (stopped / silent
    /// probe / sax-suppressed diagnostics pass).
    pub(crate) fn sax_blocked(&self) -> bool {
        self.is_sax_disabled() || self.probe || self.sax_suppressed
    }

    /// Whether an event at the tokenizer's current byte position must be
    /// skipped because it lies at or below the already-delivered prefix of the
    /// accumulated input (eager-partial delivery resume, SP-14.3.1-6). Events
    /// fire after their token was consumed, so the current position is the
    /// token's end: a token ending at or before the boundary was delivered by
    /// the earlier partial parse; only tokens ending past it are new.
    fn below_delivery_boundary(&self) -> bool {
        if self.sax_suppress_until == 0 {
            return false;
        }
        // The boundary is a DOCUMENT byte offset. While an entity sub-parse is
        // active the current input is the entity's replacement text, whose
        // offsets are not comparable to it; those events belong to the
        // REFERENCE, so their document position is the BASE input's cursor at
        // the reference (already advanced past `&name;` when the sub-parse
        // starts) — the same position the `reference` event is measured at.
        let pos = if self.tokenizer.input().depth() > 1 {
            self.tokenizer.input().base_ref().pos().2
        } else {
            self.tokenizer.input().current_pos().2
        };
        pos <= self.sax_suppress_until
    }

    /// Fire `startDocument` SAX event.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` whose
    ///   `sax` is a valid `_xmlSAXHandler` and whose `userData` matches the
    ///   handler.
    pub(crate) fn sax_start_document(&mut self) {
        // startDocument fires once per parse session: any parse with a
        // delivery boundary is a continuation of an earlier eager-partial
        // parse that already fired it (SP-14.3.1-6).
        if self.sax_blocked() || self.sax_suppress_until > 0 {
            return;
        }
        unsafe {
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;
            SaxDispatcher::start_document(sax, ctx);
        }
    }

    /// Fire `endDocument` SAX event.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` whose
    ///   `sax` is a valid `_xmlSAXHandler` and whose `userData` matches the
    ///   handler.
    pub(crate) fn sax_end_document(&mut self) {
        if self.sax_blocked() {
            return;
        }
        unsafe {
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;
            SaxDispatcher::end_document(sax, ctx);
        }
    }

    /// Dispatch `endDocument` UNCONDITIONALLY, bypassing the SAX block gate.
    ///
    /// Upstream `xmlFinishDocument` calls `sax->endDocument` without ever
    /// consulting `disableSAX`:
    ///
    /// ```c
    /// if ((ctxt->sax) && (ctxt->sax->endDocument != NULL))
    ///     ctxt->sax->endDocument(ctxt->userData);
    /// ```
    ///
    /// That difference is observable: a fatal error raised immediately before
    /// finishing (the encoder flush in `xmlParserCheckEOF`) sets
    /// `disableSAX = 1`, and the oracle STILL delivers `endDocument`
    /// afterwards — `error 81`, then `endDocument`. Using the policy-bearing
    /// [`Self::sax_end_document`] there would silently drop the event while
    /// still recording it as delivered.
    pub(crate) fn finalize_end_document(&mut self) {
        unsafe {
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;
            SaxDispatcher::end_document(sax, ctx);
        }
    }

    /// Fire `startElement` SAX event with namespace processing.
    ///
    /// `attrs` is a list of `(prefix, localname, value)` tuples.
    /// `ns_decls` is a list of `(prefix, uri)` tuples.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with
    ///   valid `sax`/`userData`; `myDoc` must be NULL or a valid `_xmlDoc`;
    ///   `node` may be NULL or a valid `_xmlNode` (for `tree::search_ns`);
    ///   `attrs` and `ns_decls` are caller-owned slices live for the call;
    ///   the NUL-terminated C strings passed to the SAX callback are
    ///   heap buffers owned by this call and released after the synchronous
    ///   dispatch returns (the SAX contract only guarantees their validity
    ///   for the duration of the callback).
    fn sax_start_element(
        &mut self,
        _name: &[u8],
        _raw_attributes: &[(Vec<u8>, Vec<u8>, bool)],
        attrs: &[(Option<Vec<u8>>, Vec<u8>, Vec<u8>, bool)],
        ns_decls: &[(Vec<u8>, Vec<u8>)],
        prefix_opt: Option<Vec<u8>>,
        localname: Vec<u8>,
        end_pos: usize,
    ) {
        if self.sax_blocked() || self.below_delivery_boundary() {
            return;
        }
        self.sync_input_position();
        // UPSTREAM-PARITY: `cur` sits at the tag's closing `>` when the SAX
        // start-element callback fires (depth-error window capture).
        self.sync_cur_at(end_pos);

        // UPSTREAM-PARITY (SAX2.c xmlSAX2StartElementNs): the first validity
        // check runs before the element is processed — a validating parse
        // with no DTD at all (no external subset and no populated internal
        // subset) raises XML_DTD_NO_DTD (522) "Validation failed: no DTD
        // found !" through the DTD domain ("validity error"), clears
        // ctxt->valid, and disables further validation (ctxt->validate = 0).
        // The error is attributed to `end_pos` — the tag's closing `>` /
        // `/>` — exactly where upstream's cur sits when the SAX callback
        // fires (xmlParseStartTag2 calls startElementNs before consuming
        // the tag end). This is what XML_PARSE_DTDVALID consumers observe
        // (parse2.c / parse4.c / reader2.c check ctxt->valid; Phase-12
        // EXTERNAL-CONSUMERS court).
        unsafe {
            let ctxt = self.ctxt;
            if (*ctxt).validate != 0 {
                let my_doc = (*ctxt).myDoc;
                let no_dtd = my_doc.is_null()
                    || ((*my_doc).extSubset.is_null()
                        && ((*my_doc).intSubset.is_null()
                            || ((*(*my_doc).intSubset).notations.is_null()
                                && (*(*my_doc).intSubset).elements.is_null()
                                && (*(*my_doc).intSubset).attributes.is_null()
                                && (*(*my_doc).intSubset).entities.is_null())));
                if no_dtd {
                    self.raise_error_at(
                        XML_FROM_DTD,
                        XML_DTD_NO_DTD,
                        xmlErrorLevel::XML_ERR_ERROR as c_int,
                        "Validation failed: no DTD found !".to_string(),
                        None,
                        None,
                        None,
                        0,
                        end_pos,
                    );
                    (*ctxt).valid = 0;
                    (*ctxt).validate = 0;
                }
            }
        }

        // The element's (prefix, local) split is computed ONCE by the caller
        // (`parse_element_start`, via the shared `split_qname_bytes`), because
        // the namespace validation there needs the same answer — including the
        // `a:b:c` case where upstream keeps the WHOLE span as the local name.
        // Resolve the prefix against this element's namespace declarations
        // and, when not declared here, the ancestor scope (upstream
        // xmlParserNsLookupUri walks the parser's in-scope namespace stack).
        let my_doc = unsafe { (*self.ctxt).myDoc };
        let parent_node = unsafe { (*self.ctxt).node };
        let resolve_uri = |prefix: Option<&[u8]>| -> Option<Vec<u8>> {
            // Own declarations win (the nearest in-scope binding).
            if let Some(p) = prefix {
                if p == b"xml" {
                    return Some(b"http://www.w3.org/XML/1998/namespace".to_vec());
                }
                if let Some((_, u)) = ns_decls.iter().find(|(dp, _)| dp == p) {
                    return Some(u.clone());
                }
            } else if let Some((_, u)) = ns_decls.iter().find(|(dp, _)| dp.is_empty()) {
                return Some(u.clone());
            }
            // Ancestor scope. For a pure-SAX parse there is no tree
            // (ctxt->node == NULL), so walk the parser-scoped namespace
            // stack — upstream ctxt->nsTab, pushed by xmlParseStartTag2 when
            // the xmlns declarations are processed and popped at element end
            // (SP-14.3.1-3, bug25666/xml009/xml010).
            if parent_node.is_null() {
                for (sp, su) in self.ns_scope.iter().rev() {
                    match prefix {
                        Some(p) => {
                            if sp == p {
                                if su.is_empty() {
                                    // xmlns:p="" is a rejected declaration
                                    // and never reaches the scope; an empty
                                    // default href means the element is in
                                    // NO namespace (URI NULL).
                                    return None;
                                }
                                return Some(su.clone());
                            }
                        }
                        None => {
                            if sp.is_empty() {
                                if su.is_empty() {
                                    return None;
                                }
                                return Some(su.clone());
                            }
                        }
                    }
                }
            }
            unsafe {
                if !parent_node.is_null() {
                    // UPSTREAM-PARITY (parser.c xmlParserNsLookupUri): a
                    // NULL prefix resolves the DEFAULT namespace
                    // (xmlSearchNs(doc, node, NULL) matches the
                    // prefix-less declaration); searching with an empty
                    // string would never match because the default
                    // declaration's prefix is NULL, not "".
                    let ns = if let Some(p) = prefix {
                        let mut pb = p.to_vec();
                        pb.push(0);
                        crate::libxml2::xml::tree::search_ns(
                            my_doc,
                            parent_node,
                            pb.as_ptr() as *const xmlChar,
                        )
                    } else {
                        crate::libxml2::xml::tree::search_ns(my_doc, parent_node, ptr::null())
                    };
                    if !ns.is_null() && !(*ns).href.is_null() {
                        let mut l = 0usize;
                        while *(*ns).href.add(l) != 0 {
                            l += 1;
                        }
                        return Some(core::slice::from_raw_parts((*ns).href, l).to_vec());
                    }
                }
            }
            None
        };
        let uri: Option<Vec<u8>> = resolve_uri(prefix_opt.as_deref());

        unsafe {
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;

            // Build the namespace array for SAX2: [prefix1, uri1, prefix2, uri2, ...]
            let mut ns_vec: Vec<*const xmlChar> = Vec::with_capacity(ns_decls.len() * 2);
            for (prefix, uri) in ns_decls {
                let prefix_cstr = if prefix.is_empty() {
                    ptr::null()
                } else {
                    Self::vec_to_cstr_null(prefix)
                };
                // UPSTREAM-PARITY: xmlns="" declares an empty (not NULL)
                // namespace URI — xmlNewNs stores href="". A static empty
                // string keeps the non-NULL contract without a per-
                // declaration heap allocation (Phase 16 ASan fuzz fix: the
                // previous vec + forget variant leaked one byte per
                // declaration and could never be reclaimed).
                let uri_cstr = if uri.is_empty() {
                    c"".as_ptr() as *const xmlChar
                } else {
                    Self::vec_to_cstr_null(uri)
                };
                ns_vec.push(prefix_cstr);
                ns_vec.push(uri_cstr);
            }

            // Build the attribute array for SAX2: [localname1, prefix1, uri1, valueStart1, valueEnd1, ...]
            let mut attr_vec: Vec<*const xmlChar> = Vec::with_capacity(attrs.len() * 5);
            for (prefix, localname, value, _had_ref) in attrs {
                let local_cstr = Self::vec_to_cstr_null(localname);
                let prefix_cstr = prefix
                    .as_ref()
                    .map(|p| Self::vec_to_cstr_null(p))
                    .unwrap_or(ptr::null());
                // Resolve the attribute prefix against the namespace
                // declarations and the ancestor scope (upstream
                // xmlParserNsLookupUri).
                let uri_cstr = match prefix {
                    Some(p) => resolve_uri(Some(p))
                        .map(|u| Self::vec_to_cstr_null(&u))
                        .unwrap_or(ptr::null()),
                    _ => ptr::null(),
                };
                // UPSTREAM-PARITY: the SAX2 atts array value pointer is
                // never NULL — an EMPTY value (`bar=""`) points at the
                // empty string with valueEnd == valueStart (xmlParseStartTag2
                // hands SAX2 the raw in-place value). A NULL start would make
                // the tree builder drop the attribute entirely.
                let value_cstr = if value.is_empty() {
                    c"".as_ptr() as *const xmlChar
                } else {
                    Self::vec_to_cstr_null(value)
                };
                attr_vec.push(local_cstr);
                attr_vec.push(prefix_cstr);
                attr_vec.push(uri_cstr);
                attr_vec.push(value_cstr);
                // UPSTREAM-PARITY (parser.c xmlParseStartTag2, SAX2 atts
                // array): valueEnd is ALWAYS valueStart + length. The byte
                // AT valueEnd differs by case — for a raw in-place value it
                // is the closing quote; when the value was duplicated
                // (reference present / normalization) it is the NUL
                // terminator (*valueEnd == 0), which SAX2.c
                // xmlSAX2AttributeNs uses to choose the compact
                // xmlSAX2TextNode path vs the non-compact
                // xmlNodeParseAttValue path (R-000120). External SAX2
                // consumers (PHP ext/xml compat) compute the value length
                // as valueEnd - valueStart unconditionally, so NULL is
                // never valid here.
                attr_vec.push({ value_cstr.add(value.len()) } as *const xmlChar);
            }

            // UPSTREAM-PARITY (parser.c xmlParseStartTag2 "Default
            // attributes"): DTD defaults from the internal subset
            // (ctxt->attsDefault) that are not already present on the tag are
            // appended to the SAX2 attribute set and counted in nb_defaulted
            // (SP-14.3.1-4, bug35447). Keyed by the element's local name
            // first, then the raw QName as written in the ATTLIST.
            let mut nb_defaulted: c_int = 0;
            let default_entries: Vec<(Vec<u8>, Vec<u8>)> = self
                .dtd_attr_defaults
                .iter()
                .find(|(n, _)| n == &localname || n == _name)
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            for (dname, dval) in &default_entries {
                if dname == b"xmlns" || dname.starts_with(b"xmlns:") {
                    continue;
                }
                let (dprefix, dlocal) = match dname.iter().position(|&b| b == b':') {
                    Some(c) => (Some(dname[..c].to_vec()), dname[c + 1..].to_vec()),
                    None => (None, dname.clone()),
                };
                // Skip defaults already present on the tag (the attribute's
                // own binding wins).
                if attrs.iter().any(|(p, l, _, _)| {
                    l == &dlocal
                        && match (p, &dprefix) {
                            (Some(p), Some(dp)) => p == dp,
                            (None, None) => true,
                            _ => false,
                        }
                }) {
                    continue;
                }
                let local_cstr = Self::vec_to_cstr_null(&dlocal);
                let prefix_cstr = dprefix
                    .as_ref()
                    .map(|p| Self::vec_to_cstr_null(p))
                    .unwrap_or(ptr::null());
                let uri_cstr = match dprefix.as_deref() {
                    Some(dp) => resolve_uri(Some(dp))
                        .map(|u| Self::vec_to_cstr_null(&u))
                        .unwrap_or(ptr::null()),
                    None => ptr::null(),
                };
                // Same empty-value rule as the tag's own attributes (a
                // NULL start would drop the defaulted attribute).
                let value_cstr = if dval.is_empty() {
                    c"".as_ptr() as *const xmlChar
                } else {
                    Self::vec_to_cstr_null(dval)
                };
                attr_vec.push(local_cstr);
                attr_vec.push(prefix_cstr);
                attr_vec.push(uri_cstr);
                attr_vec.push(value_cstr);
                attr_vec.push({ value_cstr.add(dval.len()) } as *const xmlChar);
                nb_defaulted += 1;
            }

            let localname_cstr = self.sax_name_cstr(&localname);
            let prefix_cstr = prefix_opt
                .as_ref()
                .map(|p| Self::vec_to_cstr_null(p))
                .unwrap_or(ptr::null());
            let uri_cstr = uri
                .as_ref()
                .map(|u| Self::vec_to_cstr_null(u))
                .unwrap_or(ptr::null());
            let nb_namespaces = ns_decls.len() as c_int;
            let namespaces_ptr = if ns_vec.is_empty() {
                ptr::null_mut()
            } else {
                ns_vec.as_mut_ptr()
            };
            let nb_attributes = (attrs.len() as c_int) + nb_defaulted;
            let attributes_ptr = if attr_vec.is_empty() {
                ptr::null_mut()
            } else {
                attr_vec.as_mut_ptr()
            };
            // The element name is dictionary-owned when the parser interns
            // names (sax_name_cstr) — that pointer must never be freed here;
            // the no-dict fallback heap copy is released after dispatch.
            let ctxt = self.ctxt;
            let localname_dict_owned =
                (*ctxt).dictNames != 0 && !(*ctxt).dict.is_null() && !localname.is_empty();

            // UPSTREAM-PARITY (SAX2.c): every pointer handed to a SAX2
            // callback — the namespaces array, the attributes array and all
            // strings they reference — is only valid FOR THE DURATION of the
            // callback; consumers that need them longer must copy (the
            // default tree-builder xmlSAX2StartElementNs does). Dispatch is
            // synchronous, so every heap buffer allocated above is released
            // the moment the callback returns (Phase 16 ASan fuzz fix: the
            // previous forget() leaked every namespace declaration and
            // attribute name/value on EVERY start tag — the dominant parser
            // leak).
            SaxDispatcher::start_element(
                sax,
                ctx,
                localname_cstr,
                prefix_cstr,
                uri_cstr,
                nb_namespaces,
                namespaces_ptr,
                nb_attributes,
                nb_defaulted,
                attributes_ptr,
            );

            // ns_vec layout: [prefix0, uri0, prefix1, uri1, ...]. NULL
            // prefixes (no declared prefix) and the static empty URI
            // (xmlns="" — c"") must not be freed; every other slot is an
            // individually xmlMalloc'd buffer.
            let static_empty = c"".as_ptr() as *const xmlChar;
            for &p in &ns_vec {
                if !p.is_null() && p != static_empty {
                    crate::libxml2::abi::allocator::xmlFreeImpl(p as *mut c_void);
                }
            }
            // attr_vec layout: five slots per attribute/local entry
            // [local, prefix, uri, value_start, value_end]. value_end is an
            // INTERIOR alias of value_start (value_start + len) and must not
            // be freed; value_start may be the static c"" for an empty
            // value. Only slots 0..=3 of each group are candidates.
            let attr_groups = attr_vec.len() / 5;
            for g in 0..attr_groups {
                for slot in 0..4 {
                    let p = attr_vec[g * 5 + slot];
                    if !p.is_null() && p != c"".as_ptr() as *const xmlChar {
                        crate::libxml2::abi::allocator::xmlFreeImpl(p as *mut c_void);
                    }
                }
            }
            if !localname_dict_owned && !localname_cstr.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(localname_cstr as *mut c_void);
            }
            if !prefix_cstr.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(prefix_cstr as *mut c_void);
            }
            if !uri_cstr.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(uri_cstr as *mut c_void);
            }
        }
    }

    /// Fire a SAX1 `startElement` event (upstream `xmlParseStartTag` SAX1
    /// dispatch): the RAW QName and a NULL-terminated SAX1 attribute array
    /// `[name1, value1, name2, value2, ..., NULL]` built from every
    /// attribute — xmlns declarations included, no namespace processing.
    ///
    /// `attributes` is the substituted `(raw_name, value, had_ref)` list.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with
    ///   valid `sax`/`userData`; the caller-owned slices live for the call;
    ///   the NUL-terminated C strings passed to the SAX callback are
    ///   heap buffers owned by this call and released after the synchronous
    ///   dispatch returns.
    fn sax1_start_element(
        &mut self,
        name: &[u8],
        attributes: &[(Vec<u8>, Vec<u8>, bool)],
        end_pos: usize,
    ) {
        if self.sax_blocked() || self.below_delivery_boundary() {
            return;
        }
        self.sync_input_position();
        // UPSTREAM-PARITY: `cur` sits at the tag's closing `>` when the SAX
        // start-element callback fires.
        self.sync_cur_at(end_pos);
        unsafe {
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;
            let name_cstr = Self::vec_to_cstr_null(name);
            let mut att_vec: Vec<*const xmlChar> = Vec::with_capacity(attributes.len() * 2 + 1);
            for (n, v, _had_ref) in attributes {
                att_vec.push(Self::vec_to_cstr_null(n));
                att_vec.push(Self::vec_to_cstr_null(v));
            }
            att_vec.push(ptr::null());
            let atts_ptr = att_vec.as_ptr() as *mut *const xmlChar;
            // Dispatch through the context's own SAX struct: `userData` is
            // the consumer's opaque context (PHP ext/xml compat passes its
            // XML_Parser object) and must NOT be reinterpreted as a parser
            // context here.
            if let Some(cb) = sax.startElement {
                cb(ctx, name_cstr, atts_ptr);
            }
            // UPSTREAM-PARITY (SAX2.c xmlSAX2StartElement): the SAX1 atts
            // array and the strings it references are only valid for the
            // duration of the callback. Dispatch is synchronous, so every
            // buffer is released on return (Phase 16 ASan fuzz fix: the
            // previous forget() leaked the element name and every attribute
            // name/value on each SAX1 start tag). The trailing NULL
            // terminator and any NULL slots (empty values) are skipped.
            if !name_cstr.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
            }
            let pairs = att_vec.len().saturating_sub(1);
            for i in 0..pairs {
                let p = att_vec[i];
                if !p.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(p as *mut c_void);
                }
            }
        }
    }

    /// Fire `endElement` SAX event.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with
    ///   valid `sax`/`userData`; `name` is a caller-owned slice live for the
    ///   call.
    pub(crate) fn sax_end_element(&mut self, name: &[u8]) {
        if self.sax_blocked() || self.below_delivery_boundary() {
            return;
        }
        // UPSTREAM-PARITY (parser.c xmlParseEndTag1/xmlParseEndTag2): the
        // endElement/endElementNs callback fires with the input already past
        // the end tag's closing '>' — xml_get_current_line_number/column/
        // byte_index report that position (bug26614: `</DATA> at line 9, col
        // %d (byte 96)`, one byte past the '>' of `</data>`). The end tag was
        // fully consumed by the tokenizer, so syncing here publishes the
        // position right after the tag (SP-14.3.1-5).
        self.sync_input_position();
        // SAX1 consumers (upstream xmlParseEndTag1) receive the raw QName
        // through the SAX1 endElement callback with no namespace processing.
        if !self.sax2_mode() {
            if !self.is_sax_disabled() {
                unsafe {
                    let sax = &*(*self.ctxt).sax;
                    let ctx = (*self.ctxt).userData;
                    let name_cstr = Self::vec_to_cstr_null(name);
                    if let Some(cb) = sax.endElement {
                        cb(ctx, name_cstr);
                    }
                    // SAX contract: the name pointer is only valid for the
                    // duration of the synchronous callback (Phase 16 ASan
                    // fuzz fix: previously leaked one buffer per SAX1 end
                    // tag).
                    if !name_cstr.is_null() {
                        crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
                    }
                }
            }
            return;
        }
        // UPSTREAM-PARITY (SAX2.c xmlSAX2EndElementNs): a validating parse
        // checks the just-closed element against the DTD before the node is
        // popped. The full per-element check (declaration lookup across both
        // subsets + etype-specific content checks) runs with the upstream
        // diagnostics attributed to the end-tag position; ctxt->valid is
        // cleared on every violation (XML_PARSE_DTDVALID consumers observe
        // the element errors, e.g. lxml `dtd_validation=True`).
        self.validate_end_element();
        unsafe {
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;
            // UPSTREAM-PARITY (parser.c xmlParseElementEnd): the
            // endElementNs callback receives the LOCAL name (ctxt->name),
            // the opening tag's prefix and its URI (tag->prefix / tag->URI)
            // — never the raw QName — so namespaced consumers (lxml's
            // _MultiTagMatcher) match end events like start events.
            //
            // The split uses the SAME `xmlParseQNameHashed` rule as the start
            // tag (`split_qname_bytes`): `</a:b:c>` reports
            // `local=[a:b:c] prefix=` for the end event too (`name-colon`).
            let (prefix_opt, localname, _) = split_qname_bytes(name);
            let name_cstr = self.sax_name_cstr(&localname);
            let prefix_cstr = prefix_opt
                .as_ref()
                .map(|p| Self::vec_to_cstr_null(p))
                .unwrap_or(ptr::null());
            // uri_cstr is a heap copy ONLY for a pure-SAX parse (no tree,
            // resolved through the parser-scoped ns stack); with a tree it
            // aliases the node namespace's href, which is tree-owned and must
            // never be freed here.
            let (uri_cstr, uri_cstr_owned) = {
                let node = (*self.ctxt).node;
                if node.is_null() {
                    // Pure-SAX parse (no tree): resolve through the
                    // parser-scoped namespace stack (upstream ctxt->nsTab).
                    let prefix = prefix_opt.as_deref();
                    let uri = self
                        .ns_scope
                        .iter()
                        .rev()
                        .find(|(p, _)| match prefix {
                            Some(pf) => p == pf,
                            None => p.is_empty(),
                        })
                        .map(|(_, u)| u.clone());
                    match uri {
                        Some(u) => {
                            if u.is_empty() {
                                // xmlns="" undeclares the default namespace:
                                // the SAX2 URI is NULL, not "".
                                (ptr::null(), false)
                            } else {
                                (Self::vec_to_cstr_null(&u), true)
                            }
                        }
                        None => (ptr::null(), false),
                    }
                } else {
                    let ns = (*node).ns;
                    if ns.is_null() {
                        (ptr::null(), false)
                    } else {
                        ((*ns).href, false)
                    }
                }
            };
            SaxDispatcher::end_element(sax, ctx, name_cstr, prefix_cstr, uri_cstr);
            // SAX contract: every pointer is only valid for the duration of
            // the synchronous callback (Phase 16 ASan fuzz fix: previously
            // leaked the local name, prefix and pure-SAX URI per end tag).
            let ctxt = self.ctxt;
            let localname_dict_owned =
                (*ctxt).dictNames != 0 && !(*ctxt).dict.is_null() && !localname.is_empty();
            if !localname_dict_owned && !name_cstr.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
            }
            if !prefix_cstr.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(prefix_cstr as *mut c_void);
            }
            if uri_cstr_owned && !uri_cstr.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(uri_cstr as *mut c_void);
            }
        }
    }

    /// UPSTREAM-PARITY (SAX2.c xmlSAX2EndElementNs): per-element DTD
    /// validation of the just-closed element, run before the node is popped
    /// (children are complete). Mirrors the tree path of upstream
    /// `xmlValidateOneElement` (valid.c): declaration lookup across the
    /// INTERNAL and EXTERNAL subsets (xmlValidGetElemDecl), then the
    /// etype-specific content checks (UNDEFINED / EMPTY / ANY / MIXED /
    /// ELEMENT) with the upstream diagnostics. Errors are attributed to the
    /// end-tag position (input already past the closing '>'), so libxml
    /// consumers (php) report the end-tag line, exactly like upstream's
    /// parser-located validity errors. Attribute declarations are NOT
    /// rechecked here (upstream validates attributes at start tags).
    fn validate_end_element(&mut self) {
        unsafe {
            let ctxt = self.ctxt;
            if (*ctxt).validate == 0 || (*ctxt).wellFormed == 0 || (*ctxt).node.is_null() {
                return;
            }
            let my_doc = (*ctxt).myDoc;
            if my_doc.is_null() {
                return;
            }
            let int_dtd = (*my_doc).intSubset;
            let ext_dtd = (*my_doc).extSubset;
            if int_dtd.is_null() && ext_dtd.is_null() {
                return;
            }
            let node = (*ctxt).node;
            if (*node).type_
                != crate::libxml2::abi::types::xmlElementType::XML_ELEMENT_NODE as c_int
                || (*node).name.is_null()
            {
                return;
            }
            let node_name = (*node).name;
            let prefix = if !(*node).ns.is_null() {
                (*(*node).ns).prefix
            } else {
                ptr::null()
            };

            // Declaration lookup (xmlValidGetElemDecl): prefixed lookup on
            // both subsets first, then the plain-name fallback, internal
            // subset winning over the external subset.
            let mut decl =
                crate::libxml2::xml::validation::get_dtd_qelement_desc(int_dtd, node_name, prefix);
            if decl.is_null() && !ext_dtd.is_null() {
                decl = crate::libxml2::xml::validation::get_dtd_qelement_desc(
                    ext_dtd, node_name, prefix,
                );
            }
            if decl.is_null() {
                decl = crate::libxml2::xml::validation::get_dtd_qelement_desc(
                    int_dtd,
                    node_name,
                    ptr::null(),
                );
            }
            if decl.is_null() && !ext_dtd.is_null() {
                decl = crate::libxml2::xml::validation::get_dtd_qelement_desc(
                    ext_dtd,
                    node_name,
                    ptr::null(),
                );
            }
            if decl.is_null() {
                (*ctxt).valid = 0;
                self.raise_end_element_valid_error(
                    crate::libxml2::abi::types::XML_DTD_UNKNOWN_ELEM,
                    format!(
                        "No declaration for element {}\n",
                        crate::libxml2::xml::string::xmlstr_to_string(node_name)
                    ),
                );
                return;
            }

            use crate::libxml2::abi::types::xmlElementContentType::*;
            use crate::libxml2::abi::types::xmlElementTypeVal::*;
            let mut ret = 1;
            match (*decl).etype {
                t if t == XML_ELEMENT_TYPE_UNDEFINED as c_int => {
                    (*ctxt).valid = 0;
                    self.raise_end_element_valid_error(
                        crate::libxml2::abi::types::XML_DTD_UNKNOWN_ELEM,
                        format!(
                            "No declaration for element {}\n",
                            crate::libxml2::xml::string::xmlstr_to_string(node_name)
                        ),
                    );
                    return;
                }
                t if t == XML_ELEMENT_TYPE_EMPTY as c_int => {
                    if !(*node).children.is_null() {
                        ret = 0;
                        self.raise_end_element_valid_error(
                            528, // XML_DTD_NOT_EMPTY
                            format!(
                                "Element {} was declared EMPTY this one has content\n",
                                crate::libxml2::xml::string::xmlstr_to_string(node_name)
                            ),
                        );
                    }
                }
                t if t == XML_ELEMENT_TYPE_ANY as c_int => {}
                t if t == XML_ELEMENT_TYPE_MIXED as c_int => {
                    let content = (*decl).content;
                    if !content.is_null() && (*content).type_ == XML_ELEMENT_CONTENT_PCDATA as c_int
                    {
                        // Declared #PCDATA: any element child is an error.
                        let mut child = (*node).children;
                        while !child.is_null() {
                            if (*child).type_
                                == crate::libxml2::abi::types::xmlElementType::XML_ELEMENT_NODE
                                    as c_int
                            {
                                ret = 0;
                                self.raise_end_element_valid_error(
                                    529, // XML_DTD_NOT_PCDATA
                                    format!(
                                        "Element {} was declared #PCDATA but contains non text nodes\n",
                                        crate::libxml2::xml::string::xmlstr_to_string(node_name)
                                    ),
                                );
                                break;
                            }
                            child = (*child).next;
                        }
                    } else {
                        // Mixed list: every element child must be listed.
                        let mut child = (*node).children;
                        while !child.is_null() {
                            if (*child).type_
                                == crate::libxml2::abi::types::xmlElementType::XML_ELEMENT_NODE
                                    as c_int
                            {
                                let mut fullname = (*child).name;
                                let mut owned: *mut xmlChar = ptr::null_mut();
                                if !(*child).ns.is_null() && !(*(*child).ns).prefix.is_null() {
                                    fullname = crate::libxml2::xml::string::build_qname(
                                        (*child).name,
                                        (*(*child).ns).prefix,
                                        ptr::null_mut(),
                                        0,
                                    );
                                    owned = fullname as *mut xmlChar;
                                }
                                let ok = crate::libxml2::xml::validation::validate_check_mixed(
                                    ptr::null_mut(),
                                    content,
                                    fullname,
                                );
                                if ok != 1 {
                                    ret = 0;
                                    self.raise_end_element_valid_error(
                                        515, // XML_DTD_INVALID_CHILD
                                        format!(
                                            "Element {} is not declared in {} list of possible children\n",
                                            crate::libxml2::xml::string::xmlstr_to_string(fullname),
                                            crate::libxml2::xml::string::xmlstr_to_string(node_name)
                                        ),
                                    );
                                }
                                if !owned.is_null() {
                                    crate::libxml2::abi::allocator::xmlFreeImpl(
                                        owned as *mut c_void,
                                    );
                                }
                            }
                            child = (*child).next;
                        }
                    }
                }
                t if t == XML_ELEMENT_TYPE_ELEMENT as c_int => {
                    // Element-only content: collect child element qnames and
                    // check against the content model.
                    let mut names: Vec<*const xmlChar> = Vec::new();
                    let mut owned: Vec<*mut xmlChar> = Vec::new();
                    let mut child = (*node).children;
                    while !child.is_null() {
                        if (*child).type_
                            == crate::libxml2::abi::types::xmlElementType::XML_ELEMENT_NODE as c_int
                        {
                            let mut fullname = (*child).name;
                            if !(*child).ns.is_null() && !(*(*child).ns).prefix.is_null() {
                                let fnp = crate::libxml2::xml::string::build_qname(
                                    (*child).name,
                                    (*(*child).ns).prefix,
                                    ptr::null_mut(),
                                    0,
                                );
                                if !fnp.is_null() {
                                    fullname = fnp;
                                    owned.push(fnp);
                                }
                            }
                            names.push(fullname);
                        }
                        child = (*child).next;
                    }
                    let result =
                        crate::libxml2::xml::dtd::valid_content_model((*decl).content, &names);
                    for n in owned {
                        crate::libxml2::abi::allocator::xmlFreeImpl(n as *mut c_void);
                    }
                    if result != crate::libxml2::xml::dtd::ContentModelResult::Valid {
                        ret = 0;
                        // expecting/got formatting (valid.c
                        // xmlValidateElementContent warn branch).
                        let elem_str = crate::libxml2::xml::string::xmlstr_to_string(node_name);
                        let expr = snprintf_element_content((*decl).content, true);
                        let got = snprintf_children_list((*node).children);
                        self.raise_end_element_valid_error(
                            504, // XML_DTD_CONTENT_MODEL
                            format!(
                                "Element {} content does not follow the DTD, expecting {}, got {}\n",
                                elem_str, expr, got
                            ),
                        );
                    }
                }
                _ => {}
            }
            (*ctxt).valid &= ret;
        }
    }

    /// Raise one validity error of an `<!ATTLIST>` declaration (upstream
    /// xmlErrValidNode / xmlErrValidWarning from xmlAddAttributeDecl) at
    /// `at`, or at the current position.
    fn raise_attlist_valid(
        &mut self,
        domain: c_int,
        code: c_int,
        level: c_int,
        msg: String,
        at: Option<usize>,
    ) {
        match at {
            Some(pos) => self.raise_error_at(domain, code, level, msg, None, None, None, 0, pos),
            None => self.raise_error_now(domain, code, level, msg, None, None, None, 0),
        }
    }

    /// Raise one parse-time DTD validity error at the end-tag position.
    fn raise_end_element_valid_error(&mut self, code: c_int, msg: String) {
        unsafe {
            (*self.ctxt).valid = 0;
        }
        self.sync_input_position();
        let byte_pos = self.tokenizer.current_pos().2;
        self.raise_error_at(
            crate::libxml2::abi::types::XML_FROM_VALID,
            code,
            crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_ERROR as c_int,
            msg,
            None,
            None,
            None,
            0,
            byte_pos,
        );
    }

    /// Resolve an [`XmlText`] to its bytes (§16.5.3): an owned payload
    /// returns the Vec; a span reads the base input's data range (valid for
    /// the token's lifetime — see [`XmlText`]'s safety contract; the parser
    /// consumes each Characters/CDATA/Comment token synchronously in the
    /// same loop iteration that produced it).
    fn resolve_text<'a>(&'a self, t: &'a XmlText) -> &'a [u8] {
        match t {
            XmlText::Owned(v) => v,
            XmlText::Span { start, end } => self.tokenizer.input().base_input_range(*start, *end),
        }
    }

    /// §16.5.3 whitespace test over a token payload: whether EVERY byte is
    /// XML whitespace (the NOBLANKS / prolog / epilog gates).
    fn text_is_whitespace_only(&self, t: &XmlText) -> bool {
        let b = self.resolve_text(t);
        b.iter()
            .all(|&x| x == b' ' || x == b'\t' || x == b'\n' || x == b'\r')
    }

    /// The two raw bytes at and immediately after the base input's cursor
    /// (NUL past the materialized end, matching libxml2's NUL sentinel).
    fn raw_at_cursor(&self) -> (u8, u8) {
        let pos = self.base_input().pos().2;
        let len = self.base_input().len();
        let byte = |k: usize| -> u8 {
            if k < len {
                self.base_input().raw_range(k, k + 1)[0]
            } else {
                0
            }
        };
        (byte(pos), byte(pos + 1))
    }

    /// Upstream `areBlanks` (parser.c 2.15.3): whether a whitespace-only run is
    /// IGNORABLE under `XML_PARSE_NOBLANKS`.
    ///
    /// `raw`/`nxt1` are the bytes at and immediately after the input cursor —
    /// the run has already been consumed, so `raw` is the byte that follows
    /// it. The decisive case is a leaf element such as `<b>  </b>`: the run has
    /// no element siblings, so it is the element's character content and must
    /// be KEPT even though it is all whitespace. Dropping it (the pre-`areBlanks`
    /// behaviour) turned `<b>  </b>` into `<b/>`.
    ///
    /// Three early exits keep the run:
    ///
    /// 1. `*ctxt->space` is `1` (`xml:space="preserve"`) or `-2` (this
    ///    element already produced significant character data — the marker is
    ///    sticky for the element, which is what makes
    ///    `<measure><num>1</num>, <num>2</num>\n<unit/></measure>` keep its
    ///    newline).
    /// 2. The owning element is declared MIXED/ANY by an in-scope DTD (its
    ///    content is character data by definition); a declaration of
    ///    `XML_ELEMENT_TYPE_ELEMENT` instead DROPS the run unconditionally.
    /// 3. The heuristic below (run not at a tag boundary; leaf element; a text
    ///    sibling already present).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; `node` and
    ///   the node links it reaches must be valid or NULL.
    fn blanks_ignorable(&self, raw: u8, nxt1: u8) -> bool {
        unsafe {
            let space = (*self.ctxt).space;
            if space.is_null() || *space == 1 || *space == -2 {
                return false;
            }
            let node = (*self.ctxt).node;
            if node.is_null() {
                return false;
            }
            // UPSTREAM-PARITY (areBlanks step 3): a DTD declaration for the
            // element settles the question. The lookup is by (local name,
            // prefix) against the internal and then the external subset, and
            // the "element content" declaration is the only one that makes
            // blanks ignorable — ANY/MIXED content is character data.
            if let Some(etype) = dtd_element_content_type(self.ctxt, node) {
                if etype == XML_ELEMENT_TYPE_ELEMENT as c_int {
                    return true;
                }
                if etype == XML_ELEMENT_TYPE_ANY as c_int
                    || etype == XML_ELEMENT_TYPE_MIXED as c_int
                {
                    return false;
                }
            }
            // The run must end at a tag boundary (or a CR) for the heuristic
            // to apply at all.
            if raw != b'<' && raw != b'\r' {
                return false;
            }
            // `<b>  </b>`: no children yet and the run is the leaf content.
            if (*node).children.is_null() && raw == b'<' && nxt1 == b'/' {
                return false;
            }
            let last = crate::libxml2::abi::exports_misc::xmlGetLastChild(node);
            if last.is_null() {
                if (*node).type_ != XML_ELEMENT_NODE as c_int && !(*node).content.is_null() {
                    false
                } else {
                    true
                }
            } else if (*last).type_ == XML_TEXT_NODE as c_int {
                false
            } else {
                let first = (*node).children;
                !(!first.is_null() && (*first).type_ == XML_TEXT_NODE as c_int)
            }
        }
    }

    /// Upstream `xmlParserNsPush` under `XML_PARSE_NSCLEAN` (parser.c): a
    /// namespace declaration whose prefix is already in scope with the SAME
    /// URI is redundant and is dropped rather than creating a new `xmlNs`.
    ///
    /// Scope is the ancestor chain: the parser-scoped `ns_scope` stack (used
    /// by pure-SAX parses, where there are no tree nodes) plus the `nsDef`
    /// lists of the open tree ancestors. Declarations on the current element
    /// are not consulted here — upstream treats those as duplicate-attribute
    /// errors, a separate path.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; `node` and
    ///   the `nsDef` links it reaches must be valid or NULL.
    fn ns_decl_is_redundant(&self, prefix: &[u8], uri: &[u8]) -> bool {
        if unsafe { (*self.ctxt).options } & XML_PARSE_NSCLEAN == 0 {
            return false;
        }
        if self
            .ns_scope
            .iter()
            .any(|(p, u)| p.as_slice() == prefix && u.as_slice() == uri)
        {
            return true;
        }
        unsafe {
            let cstr = |p: *const xmlChar| -> Vec<u8> {
                if p.is_null() {
                    Vec::new()
                } else {
                    std::ffi::CStr::from_ptr(p as *const c_char)
                        .to_bytes()
                        .to_vec()
                }
            };
            let mut n = (*self.ctxt).node;
            while !n.is_null() {
                let mut ns = (*n).nsDef;
                while !ns.is_null() {
                    if cstr((*ns).prefix) == prefix && cstr((*ns).href) == uri {
                        return true;
                    }
                    ns = (*ns).next;
                }
                n = (*n).parent;
            }
        }
        false
    }

    /// Fire `characters` SAX event from a token payload (§16.5.3). A pure
    /// base-input run dispatches with a pointer into the input data — no
    /// C-string copy — exactly like upstream, which hands the SAX
    /// `characters` handler `input->cur + len` (never a NUL-terminated
    /// copy; the handler copies what it keeps).
    ///
    /// Applies upstream `xmlCharacters`: the `XML_PARSE_NOBLANKS` gate
    /// (`checkBlanks` + `areBlanks`) and the sticky "significant text seen in
    /// this element" marker (`*ctxt->space = -2`).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with
    ///   valid `sax`/`userData`; the resolved bytes of `text` are live for
    ///   the (synchronous) dispatch.
    pub(crate) fn sax_characters_text(&mut self, text: &XmlText) {
        if self.sax_blocked() || text.is_empty() || self.below_delivery_boundary() {
            return;
        }
        let check_blanks = self.xml_check_blanks();
        // Resolve under a shared reborrow and reduce to raw parts so the
        // borrow ends before the &mut self dispatch below. The NOBLANKS
        // whitespace scan runs ONLY when the gate is armed — the default path
        // must not pay a per-byte scan over every text run (criterion
        // parse/327793 regression: an unconditional `.all()` cost ~2% at
        // the largest size).
        let (ch, len, all_ws) = {
            let bytes = self.resolve_text(text);
            let all_ws = if check_blanks {
                bytes
                    .iter()
                    .all(|&b| b == b' ' || b == b'\t' || b == b'\n' || b == b'\r')
            } else {
                false
            };
            (
                bytes.as_ptr() as *const xmlChar,
                bytes.len() as c_int,
                all_ws,
            )
        };
        if all_ws {
            let (raw, nxt1) = self.raw_at_cursor();
            if self.blanks_ignorable(raw, nxt1) {
                self.deliver_ignorable_whitespace(ch, len);
                return;
            }
        }
        self.sax_characters_parts(ch, len);
        self.mark_space_significant();
    }

    /// Upstream `xmlCharacters`'s `checkBlanks`:
    ///
    /// ```c
    /// checkBlanks = (!ctxt->keepBlanks) ||
    ///               (ctxt->sax->ignorableWhitespace != ctxt->sax->characters);
    /// ```
    ///
    /// The second disjunct is the real switch: `XML_PARSE_NOBLANKS` / a
    /// `xmlKeepBlanksDefault(0)` context installs the no-op
    /// `xmlSAX2IgnorableWhitespace` into the slot, and the parser only treats
    /// a run as ignorable when that slot differs from `characters`.
    fn xml_check_blanks(&self) -> bool {
        unsafe {
            let c = &*self.ctxt;
            if c.keepBlanks == 0 {
                return true;
            }
            let sax = c.sax;
            if sax.is_null() {
                return false;
            }
            // Pointer identity, with NULL counted as a distinct value — the
            // Option<fn> comparison does exactly that.
            let iw = (*sax).ignorableWhitespace.map(|f| f as usize);
            let ch = (*sax).characters.map(|f| f as usize);
            iw != ch
        }
    }

    /// Upstream `xmlCharacters`'s ignorable branch:
    ///
    /// ```c
    /// if ((ctxt->sax->ignorableWhitespace != NULL) && (ctxt->keepBlanks))
    ///     ctxt->sax->ignorableWhitespace(ctxt->userData, buf, size);
    /// ```
    ///
    /// With `keepBlanks == 0` the run is simply dropped; with `keepBlanks !=
    /// 0` and a distinct handler (the no-op sentinel, or a consumer's own
    /// whitespace callback) the slot is invoked.
    ///
    /// # Safety
    ///
    /// - `ch` must point to `len` readable bytes; `self.ctxt` must be valid.
    fn deliver_ignorable_whitespace(&mut self, ch: *const xmlChar, len: c_int) {
        unsafe {
            let c = &*self.ctxt;
            if c.keepBlanks == 0 {
                return;
            }
            let sax = c.sax;
            if sax.is_null() || (*sax).ignorableWhitespace.is_none() {
                return;
            }
            SaxDispatcher::ignorable_whitespace(&*sax, c.userData, ch, len);
        }
    }

    /// Upstream `xmlCharacters`'s trailing marker:
    ///
    /// ```c
    /// if ((checkBlanks) && (*ctxt->space == -1))
    ///     *ctxt->space = -2;
    /// ```
    ///
    /// Once an element has delivered significant character data its
    /// `xml:space` slot becomes `-2`, which makes `areBlanks` keep every later
    /// whitespace-only run in that element.
    fn mark_space_significant(&mut self) {
        if !self.xml_check_blanks() {
            return;
        }
        unsafe {
            let space = (*self.ctxt).space;
            if !space.is_null() && *space == -1 {
                *space = -2;
            }
        }
    }

    /// Fire `characters` for one flush of a character-data run — upstream
    /// `xmlCharacters(ctxt, buf, size, isBlank)` from the accelerated and
    /// complex paths of `xmlParseCharDataInternal`.
    ///
    /// The push driver reproduces upstream's SEGMENTATION, so a single text
    /// node can be delivered as several `characters` events (a CR/LF, a `]`,
    /// a non-ASCII byte or the 300-byte complex-path flush each end one). Each
    /// flush goes through the same NOBLANKS gate as a whole-run delivery.
    ///
    /// Returns whether the event was actually delivered (a fatal error may
    /// have set `disableSAX` mid-run, in which case upstream's `xmlCharacters`
    /// returns before reaching the handler).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with
    ///   valid `sax`/`userData`; `data` is a caller-owned slice live for the
    ///   (synchronous) call.
    pub(crate) fn sax_characters_run(&mut self, data: &[u8]) -> bool {
        if self.sax_blocked() || data.is_empty() || self.below_delivery_boundary() {
            return false;
        }
        let check_blanks = self.xml_check_blanks();
        if check_blanks
            && data
                .iter()
                .all(|&b| b == b' ' || b == b'\t' || b == b'\n' || b == b'\r')
        {
            let (raw, nxt1) = self.raw_at_cursor();
            if self.blanks_ignorable(raw, nxt1) {
                self.deliver_ignorable_whitespace(
                    data.as_ptr() as *const xmlChar,
                    data.len() as c_int,
                );
                return false;
            }
        }
        self.sax_characters(data);
        self.mark_space_significant();
        true
    }

    /// Fire `characters` SAX event for a caller-owned byte slice (entity
    /// replacement content, character references).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with
    ///   valid `sax`/`userData`; `data` is a caller-owned slice live for the
    ///   call.
    fn sax_characters(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        self.sax_characters_parts(data.as_ptr() as *const xmlChar, data.len() as c_int);
    }

    /// Dispatch a `characters` SAX event with an explicit pointer + length
    /// (§16.5.3: the pointer may point into the input data or a token's
    /// owned buffer — the callback contract is `(ch, len)` and synchronous;
    /// no NUL termination is required or guaranteed, matching upstream).
    ///
    /// # Safety
    ///
    /// - `ch` must be a valid pointer to `len` readable bytes, live for the
    ///   (synchronous) dispatch; `self.ctxt` must be valid and initialized.
    fn sax_characters_parts(&mut self, ch: *const xmlChar, len: c_int) {
        if ch.is_null() || len <= 0 {
            return;
        }
        if self.sax_blocked() || self.below_delivery_boundary() {
            return;
        }
        self.sync_input_position();
        unsafe {
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;
            SaxDispatcher::characters(sax, ctx, ch, len);
        }
    }

    /// Fire `comment` SAX event from a token payload (§16.5.3: resolves the
    /// payload, then builds the NUL-terminated string the comment callback
    /// requires).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with
    ///   valid `sax`/`userData`; the resolved bytes of `text` are live while
    ///   the (synchronous) dispatch runs.
    pub(crate) fn sax_comment(&mut self, data: &XmlText) {
        if self.sax_blocked() || self.below_delivery_boundary() {
            return;
        }
        let data_cstr: *const xmlChar = {
            let bytes = self.resolve_text(data);
            // UPSTREAM-PARITY (parser.c xmlParseComment): an empty comment is
            // delivered as an EMPTY non-NULL string (the buf == NULL branch
            // passes BAD_CAST ""), not NULL. xmlSAX2Comment then creates a
            // comment whose content is "", which the serializer emits as
            // <!----> (it skips only a NULL content). A NULL here dropped the
            // empty comment from the output (test_comment_parse_empty).
            Self::vec_to_cstr_keep_empty(bytes)
        };
        self.sync_input_position();
        unsafe {
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;
            SaxDispatcher::comment(sax, ctx, data_cstr);
            if !data_cstr.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(data_cstr as *mut c_void);
            }
        }
    }

    /// Fire `processingInstruction` SAX event.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with
    ///   valid `sax`/`userData`; `target` and `data` are caller-owned slices
    ///   live for the call.
    pub(crate) fn sax_pi(&mut self, target: &[u8], data: &[u8]) {
        if self.sax_blocked() || self.below_delivery_boundary() {
            return;
        }
        self.sync_input_position();
        unsafe {
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;
            let target_cstr = Self::vec_to_cstr_null(target);
            let data_cstr = Self::vec_to_cstr_null(data);
            SaxDispatcher::processing_instruction(sax, ctx, target_cstr, data_cstr);
            if !target_cstr.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(target_cstr as *mut c_void);
            }
            if !data_cstr.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(data_cstr as *mut c_void);
            }
        }
    }

    /// Fire `cdataBlock` SAX event from a token payload (§16.5.3: resolves
    /// the payload to raw parts — no C-string copy; the CDATA callbacks are
    /// `(ch, len)`).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` with
    ///   valid `sax`/`userData`; the resolved bytes of `data` are live while
    ///   the (synchronous) dispatch runs.
    /// libxml2 2.9.14 push `XML_PARSER_CDATA_SECTION` delivery of `data`
    /// from the input: `cdataBlock`, or `characters` without one (or under
    /// `XML_PARSE_NOCDATA`). `empty_block` is the empty-section special case,
    /// `cdataBlock("", 0)` only. Returns whether a callback ran.
    pub(crate) fn sax_cdata_push(&mut self, data: &[u8], empty_block: bool) -> bool {
        if self.sax_blocked() || self.below_delivery_boundary() {
            return false;
        }
        if data.is_empty() && !empty_block {
            return false;
        }
        self.sync_input_position();
        unsafe {
            if (*self.ctxt).sax.is_null() {
                return false;
            }
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;
            let use_chars = sax.cdataBlock.is_none()
                || ((*self.ctxt).options & crate::libxml2::abi::types::XML_PARSE_NOCDATA) != 0;
            let (ch, len) = (data.as_ptr() as *const xmlChar, data.len() as c_int);
            if empty_block {
                if use_chars {
                    return false;
                }
                SaxDispatcher::cdata_block(sax, ctx, b"\0".as_ptr(), 0);
            } else if use_chars {
                SaxDispatcher::characters(sax, ctx, ch, len);
            } else {
                SaxDispatcher::cdata_block(sax, ctx, ch, len);
            }
        }
        true
    }

    pub(crate) fn sax_cdata(&mut self, data: &XmlText) {
        if self.sax_blocked() || data.is_empty() || self.below_delivery_boundary() {
            return;
        }
        let (ch, len) = {
            let bytes = self.resolve_text(data);
            (bytes.as_ptr() as *const xmlChar, bytes.len() as c_int)
        };
        self.sync_input_position();
        unsafe {
            let sax = &*(*self.ctxt).sax;
            let ctx = (*self.ctxt).userData;
            // UPSTREAM-PARITY (parser.c xmlParseCDSect): the CDATA content
            // goes to the cdataBlock callback unless it is NULL or
            // XML_PARSE_NOCDATA is set, in which case it falls back to the
            // characters callback. Consumers (lxml's default parser nulls
            // cdataBlock for strip_cdata) rely on the fallback — the
            // pre-fix dispatch dropped the content entirely.
            let use_chars = sax.cdataBlock.is_none()
                || ((*self.ctxt).options & crate::libxml2::abi::types::XML_PARSE_NOCDATA) != 0;
            if use_chars {
                SaxDispatcher::characters(sax, ctx, ch, len);
            } else {
                SaxDispatcher::cdata_block(sax, ctx, ch, len);
            }
        }
    }

    /// Mirror the tokenizer's current (line, col) into `ctxt->input` so the
    /// default SAX tree builder can stamp node line numbers (upstream parity:
    /// nodes carry the line of their construct).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; `input`
    ///   must be NULL or a valid `_xmlParserInput` whose `line` and `col`
    ///   fields are written.
    fn sync_input_position(&mut self) {
        unsafe {
            let ctxt = &mut *self.ctxt;
            if !ctxt.input.is_null() {
                // UPSTREAM-PARITY (SP-14.3.1-8, gh20439/bug27908): repoint
                // the C input at the buffer the tokenizer is CURRENTLY
                // reading — base/cur/end/line/col — so consumers that
                // dereference input->base/cur see live source text. PHP
                // expat-compat's default-handler raw-markup emit seeks back
                // from input->cur to the tag's opening '<' and passes the
                // span to the callback. The push context's C input was wired
                // to the empty constructor buffer and the accumulated buffer
                // is rebuilt on every xmlParseChunk, so the pointers must be
                // refreshed at every event (a stale base made the seek
                // dereference a dangling 0x1 pointer).
                self.tokenizer
                    .input()
                    .current_ref()
                    .populate_parser_input_without_filename(&mut *ctxt.input);
                // `consumed` is NOT forced to 0 here any more. The populate
                // helper now derives it from the physical window
                // (`window_base_abs`), and the compat byte-index formula
                // `consumed + (cur - base)` therefore stays `cur - base` for
                // every path that never rebases (all non-driver paths, since
                // window_base_abs is 0 there). Forcing 0 would instead break
                // that identity once a driver pass has shrunk the window.
            }
        }
    }

    /// Ensure the ABI input window exists for a PUSH context whose bytes live
    /// in the parser's own input stack rather than in the constructor stash.
    ///
    /// # Safety
    ///
    /// `self.ctxt` must be a valid, initialized `_xmlParserCtxt`.
    pub(crate) unsafe fn ensure_input_window(&mut self) {
        if unsafe { (*self.ctxt).input }.is_null() {
            unsafe {
                crate::libxml2::xml::parser::helpers::setup_parser_input(
                    self.ctxt,
                    InputBuffer::for_push(&[], None),
                );
            }
        }
    }

    /// Publish the BASE input's physical window — `base`, `cur`, `end`,
    /// `consumed`, `line`, `col` — together with `inputTab` and `inputNr`.
    ///
    /// This is the driver's refresh point. It must run after any operation
    /// that can move or replace the backing storage and BEFORE any externally
    /// observable callback (SAX or error) and before returning control to the
    /// caller: `base`/`cur`/`end` borrow `InputBuffer`'s storage, so a
    /// reallocation would otherwise leave a handler observing dangling
    /// pointers — and, just as importantly, a handler would observe the wrong
    /// `cur`/line/column for the point at which it was invoked.
    ///
    /// # Safety
    ///
    /// `self.ctxt` must be a valid, initialized `_xmlParserCtxt`.
    pub(crate) unsafe fn publish_input_window(&mut self) {
        unsafe {
            self.ensure_input_window();
            let ctxt = &mut *self.ctxt;
            if ctxt.input.is_null() || ctxt.inputTab.is_null() {
                return;
            }
            // Every input on the stack is published into its own
            // `_xmlParserInput` (`inputTab[i]`), and `ctxt->input` is the TOP
            // one — upstream `xmlCtxtPushInput`/`xmlCtxtPopInput` keep exactly
            // that relation. Outside an entity sub-parse the depth is 1 and
            // this is the base document's window, unchanged.
            let stack = self.tokenizer.input();
            let depth = stack.depth();
            for i in 0..depth {
                let slot = ctxt.inputTab.add(i);
                if (*slot).is_null() {
                    continue;
                }
                stack
                    .input_at(i)
                    .populate_parser_input_without_filename(&mut **slot);
            }
            ctxt.inputNr = depth as c_int;
            let top = *ctxt.inputTab.add(depth - 1);
            if !top.is_null() {
                ctxt.input = top;
            }
        }
    }

    /// Point the C input's `cur` at an exact byte offset (upstream's `cur`
    /// sits at the tag's closing `>` when the SAX start-element callback
    /// fires — the depth-error window must be captured there,
    /// HOSTILE-FAILURE F1).
    /// Place the C `input->cur` exactly at an ABSOLUTE stream byte offset,
    /// leaving `base`/`end`/`line`/`col`/`consumed` as [`Self::sync_input_position`]
    /// published them.
    ///
    /// `byte_pos` is an absolute offset into the materialized stream, while
    /// the C `base` points at the PHYSICAL WINDOW base — which a declared
    /// encoding switch moves (`InputBuffer::window_base_abs`, reported through
    /// `consumed`). Adding the absolute offset to that base would land
    /// `cur - base` too far by the window offset, and the expat-compat byte
    /// index `consumed + (cur - base)` (PHP `XML_GetCurrentByteIndex`) would
    /// report `consumed + byte_pos` instead of `byte_pos` — the
    /// `bug26614_libxml_gte2_11` divergence for an `iso-8859-1`-declared
    /// document. Subtract the window base so the identity holds.
    ///
    /// `col` moves back with `cur`: libxml2 2.9.14's xmlParseStartTag2 calls
    /// the start-element callback before the tag's `>` or `/>` is consumed,
    /// so `input->col` (PHP `xml_get_current_column_number`, and the column
    /// of an error the callback raises) is that byte's column. The bytes from
    /// `byte_pos` to the tokenizer's position are that tag end, one line.
    fn sync_cur_at(&mut self, byte_pos: usize) {
        let wb = self.tokenizer.input().current_ref().window_base_abs();
        let (_, _, pos) = self.tokenizer.current_pos();
        let back = c_int::try_from(pos.saturating_sub(byte_pos)).unwrap_or(0);
        unsafe {
            let ctxt = &mut *self.ctxt;
            if !ctxt.input.is_null() && !(*ctxt.input).base.is_null() {
                (*ctxt.input).cur = (*ctxt.input).base.add(byte_pos.saturating_sub(wb));
                (*ctxt.input).col = ((*ctxt.input).col - back).max(1);
            }
        }
    }

    /// Materialize the xml namespace on the document (upstream keeps it on
    /// `doc->oldNs`; created once per document).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; `myDoc`
    ///   must be NULL or a valid `_xmlDoc` whose `oldNs` chain is a valid
    ///   linked list of `_xmlNs` nodes with NULL or null-terminated `prefix`
    ///   and `href`.
    fn ensure_doc_xml_ns(&mut self) {
        unsafe {
            let doc = (*self.ctxt).myDoc;
            if doc.is_null() {
                return;
            }
            let mut ns = (*doc).oldNs;
            while !ns.is_null() {
                if !(*ns).prefix.is_null()
                    && crate::libxml2::abi::exports_xml2::xmlStrEqual(
                        (*ns).prefix,
                        c"xml".as_ptr() as *const xmlChar,
                    ) != 0
                {
                    return;
                }
                ns = (*ns).next;
            }
            let new_ns =
                crate::libxml2::abi::allocator::xmlMallocZero(size_of::<_xmlNs>()) as *mut _xmlNs;
            if new_ns.is_null() {
                return;
            }
            (*new_ns).type_ = crate::libxml2::abi::types::XML_LOCAL_NAMESPACE as c_int;
            (*new_ns).href = crate::libxml2::xml::string::xml_strdup(
                c"http://www.w3.org/XML/1998/namespace".as_ptr() as *const xmlChar,
            );
            (*new_ns).prefix =
                crate::libxml2::xml::string::xml_strdup(c"xml".as_ptr() as *const xmlChar);
            (*new_ns).next = (*doc).oldNs;
            (*doc).oldNs = new_ns;
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Name stack management
    // ─────────────────────────────────────────────────────────────────────────

    /// Push an element name onto the context's name stack.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; `name`
    ///   is a caller-owned slice; the NUL-terminated copy is heap-owned by
    ///   the context nameTab and freed on pop / context teardown.
    /// Upstream `spacePush` (parser.c 2.15.3): push an `xml:space` state value
    /// onto the context's `spaceTab` stack; `ctxt->space` aliases the new top.
    ///
    /// Values: `-1` undefined, `0` `xml:space="default"`, `1`
    /// `xml:space="preserve"`, `-2` "an element's content already produced
    /// significant character data" (sticky for the element's lifetime).
    ///
    /// # Safety
    ///
    /// `self.ctxt` must be a valid, initialized `_xmlParserCtxt`.
    fn space_push(&mut self, val: c_int) {
        unsafe {
            let c = &mut *self.ctxt;
            if c.spaceNr >= c.spaceMax || c.spaceTab.is_null() {
                let new_max = if c.spaceMax <= 0 { 10 } else { c.spaceMax * 2 };
                let new_tab = crate::libxml2::abi::allocator::xmlReallocImpl(
                    c.spaceTab as *mut c_void,
                    (new_max as usize) * core::mem::size_of::<c_int>(),
                ) as *mut c_int;
                if new_tab.is_null() {
                    return;
                }
                c.spaceTab = new_tab;
                c.spaceMax = new_max;
            }
            *c.spaceTab.add(c.spaceNr as usize) = val;
            c.space = c.spaceTab.add(c.spaceNr as usize);
            c.spaceNr += 1;
        }
    }

    /// Upstream `spacePop` (parser.c 2.15.3): drop the top `xml:space` slot and
    /// re-alias `ctxt->space` to the new top (slot 0 when the stack empties).
    ///
    /// # Safety
    ///
    /// `self.ctxt` must be a valid, initialized `_xmlParserCtxt`.
    fn space_pop(&mut self) {
        unsafe {
            let c = &mut *self.ctxt;
            if c.spaceNr <= 0 {
                return;
            }
            if c.spaceTab.is_null() {
                c.spaceNr = 0;
                c.space = ptr::null_mut();
                return;
            }
            c.spaceNr -= 1;
            if c.spaceNr > 0 {
                c.space = c.spaceTab.add((c.spaceNr - 1) as usize);
            } else {
                c.space = c.spaceTab;
            }
            *c.spaceTab.add(c.spaceNr as usize) = -1;
        }
    }

    /// Upstream `xmlParseElementStart`'s space-push rule (parser.c 2.15.3):
    ///
    /// ```c
    /// if (ctxt->spaceNr == 0)      spacePush(ctxt, -1);
    /// else if (*ctxt->space == -2) spacePush(ctxt, -1);
    /// else                         spacePush(ctxt, *ctxt->space);
    /// ```
    ///
    /// The `xml:space` state is inherited, but the "significant text already
    /// seen" marker `-2` is NOT (a child element starts fresh).
    ///
    /// # Safety
    ///
    /// `self.ctxt` must be a valid, initialized `_xmlParserCtxt`.
    fn space_push_element(&mut self) {
        let val = unsafe {
            let c = &*self.ctxt;
            if c.spaceNr == 0 || c.space.is_null() {
                -1
            } else if *c.space == -2 {
                -1
            } else {
                *c.space
            }
        };
        self.space_push(val);
    }

    fn push_name(&mut self, name: &[u8]) {
        // UPSTREAM-PARITY (parser.c xmlParseElementStart): the `xml:space`
        // slot for a new element is pushed BEFORE its start tag is parsed, so
        // an `xml:space` attribute on the tag writes into the NEW element's
        // slot. Pairing it with the name stack keeps the two stacks in
        // lockstep on every open/close path.
        self.space_push_element();
        // NUL-terminated heap copy (NULL only for an empty name).
        let name_cstr = Self::vec_to_cstr_null(name);
        unsafe {
            let c = &mut *self.ctxt;
            // UPSTREAM-PARITY (parserInternals namePush): names live on the
            // context nameTab stack and ctxt->name aliases the TOP entry.
            // Growing nameTab and freeing each entry on pop (or at context
            // teardown) reclaims every name exactly once — the previous
            // single-slot overwrite leaked one buffer per element name on
            // every parse (ASan fuzz finding: 8 B per element).
            if c.nameNr >= c.nameMax {
                let new_max = if c.nameMax == 0 { 10 } else { c.nameMax * 2 };
                let new_tab = crate::libxml2::abi::allocator::xmlReallocImpl(
                    c.nameTab as *mut c_void,
                    (new_max as usize) * core::mem::size_of::<*const xmlChar>(),
                ) as *mut *const xmlChar;
                if new_tab.is_null() {
                    // OOM: drop the fresh copy, keep the old stack intact.
                    if !name_cstr.is_null() {
                        crate::libxml2::abi::allocator::xmlFreeImpl(name_cstr as *mut c_void);
                    }
                    return;
                }
                c.nameTab = new_tab;
                c.nameMax = new_max;
            }
            *c.nameTab.add(c.nameNr as usize) = name_cstr;
            c.nameNr += 1;
            c.name = name_cstr;
        }
    }

    /// Pop an element name from the context's name stack.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; the
    ///   popped name is freed and the `name` pointer restored to the new top
    ///   (or NULL when the stack empties) and must not be used afterwards.
    fn pop_name(&mut self) {
        // UPSTREAM-PARITY (parser.c xmlParseElementEnd / spacePop): the
        // element's `xml:space` slot is released together with its name.
        self.space_pop();
        unsafe {
            let c = &mut *self.ctxt;
            if c.nameNr <= 0 {
                return;
            }
            c.nameNr -= 1;
            let old = *c.nameTab.add(c.nameNr as usize);
            *c.nameTab.add(c.nameNr as usize) = ptr::null();
            if c.nameNr == 0 {
                c.name = ptr::null();
            } else {
                c.name = *c.nameTab.add((c.nameNr - 1) as usize);
            }
            if !old.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(old as *mut c_void);
            }
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Token stack / push-back
    // ─────────────────────────────────────────────────────────────────────────

    /// Push a token back onto the token stream (single-token lookahead).
    ///
    /// Push a token back onto the tokenizer's input.
    fn push_token_back(&mut self, token: &XmlToken) {
        self.tokenizer.push_back_token(token.clone());
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Error handling
    // ─────────────────────────────────────────────────────────────────────────

    /// Set an error on the parser context (legacy wrapper: ERROR level at
    /// the current position).
    fn set_error(&mut self, code: c_int, msg: &str) {
        self.raise_error_now(
            XML_FROM_PARSER,
            code,
            xmlErrorLevel::XML_ERR_ERROR as c_int,
            format!("{}\n", msg),
            None,
            None,
            None,
            0,
        );
    }

    /// Set a warning on the parser context.
    fn set_warning(&mut self, msg: &str) {
        self.raise_error_now(
            XML_FROM_PARSER,
            0,
            xmlErrorLevel::XML_ERR_WARNING as c_int,
            format!("{}\n", msg),
            None,
            None,
            None,
            0,
        );
    }

    /// Raise a parser error with upstream's full routing (11.1-M):
    /// context bookkeeping (errNo / wellFormed / nbErrors / nbWarnings),
    /// then delivery through the structured handler or the selected generic
    /// channel (which XML_PARSE_NOERROR / NOWARNING leave NULL).
    ///
    /// `line`/`col` are 1-based (col is a byte column, upstream
    /// `input->col`); `window` is the source line + 0-based caret column;
    /// `enc_bytes` feeds the `XML_ERR_INVALID_ENCODING` "Bytes:" fragment.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; the
    ///   error path dereferences `self.ctxt` directly and passes it to
    ///   `raise_error_streamed` as an opaque pointer; the tokenizer's
    ///   current input must be valid for `filename()`.
    #[allow(clippy::too_many_arguments)]
    fn raise_parser_error(
        &mut self,
        domain: c_int,
        code: c_int,
        level: c_int,
        msg: String,
        str1: Option<Vec<u8>>,
        str2: Option<Vec<u8>>,
        str3: Option<Vec<u8>>,
        int1: c_int,
        line: c_int,
        col: c_int,
        window: Option<(Vec<u8>, usize)>,
        enc_bytes: Option<([u8; 4], usize)>,
    ) {
        // Incremental probe mode (helpers::parse_chunk) keeps the context
        // bookkeeping — errNo / nbErrors / wellFormed drive the probe's
        // completeness verdict and must stay faithful — but defers every
        // DELIVERY to handlers (SP-14.3.1-3): probes re-parse the accumulated
        // buffer on each push call, so invoking the structured/generic error
        // channel here would duplicate diagnostics once the completing parse
        // runs. A probe fatal must likewise not set disableSAX = 1 (that
        // would suppress the events preceding the fatal in the completing
        // parse); catastrophic stops (disableSAX = 2) stay effective because
        // they gate the parse flow itself.
        let defer_delivery = self.probe;
        unsafe {
            // UPSTREAM-PARITY (parserInternals.c xmlCtxtVErr): catastrophic
            // errors — XML_ERR_RESOURCE_LIMIT and XML_ERR_ENTITY_LOOP (plus
            // the xmlIsCatastrophicError family) — set disableSAX = 2, which
            // really stops the parser. Other errors are suppressed once 100
            // have been reported and the document is already not well-formed;
            // a fatal error (non-recovery) disables further SAX dispatch.
            if code == XML_ERR_RESOURCE_LIMIT || code == XML_ERR_ENTITY_LOOP {
                (*self.ctxt).disableSAX = 2;
            } else {
                // Report at least one fatal error.
                if (*self.ctxt).nbErrors >= 100
                    && (level < xmlErrorLevel::XML_ERR_FATAL as c_int
                        || (*self.ctxt).wellFormed == 0)
                {
                    return;
                }
                if level == xmlErrorLevel::XML_ERR_FATAL as c_int
                    && !self.is_recovery()
                    && !defer_delivery
                {
                    (*self.ctxt).disableSAX = 1;
                }
            }

            // UPSTREAM-PARITY (parserInternals.c xmlCtxtVErr): warnings only
            // bump nbWarnings; other levels update errNo, nbErrors, and —
            // for fatal errors only — clear wellFormed.
            if level == xmlErrorLevel::XML_ERR_WARNING as c_int {
                (*self.ctxt).nbWarnings = (*self.ctxt).nbWarnings.wrapping_add(1);
            } else {
                (*self.ctxt).errNo = code;
                if level == xmlErrorLevel::XML_ERR_FATAL as c_int {
                    (*self.ctxt).wellFormed = 0;
                }
                (*self.ctxt).nbErrors = (*self.ctxt).nbErrors.wrapping_add(1);
                // 2.9.14 parser.c xmlNsErr: a namespace error (not
                // xmlNsWarn's warnings) clears nsWellFormed.
                if domain == XML_FROM_NAMESPACE {
                    (*self.ctxt).nsWellFormed = 0;
                }
            }
        }

        // libxml2 2.9.14 has no option gate here: XML_PARSE_NOERROR clears
        // the SAX error channel (apply_options), and __xmlRaiseError still
        // records the error and hands it to a structured handler.
        if !defer_delivery {
            let msg_cstr = std::ffi::CString::new(msg).unwrap_or_default();
            let s1 = str1.and_then(|s| std::ffi::CString::new(s).ok());
            let s2 = str2.and_then(|s| std::ffi::CString::new(s).ok());
            let s3 = str3.and_then(|s| std::ffi::CString::new(s).ok());
            // UPSTREAM-PARITY (parserInternals.c xmlCtxtVErr): the error
            // location is the current input's filename/line/col, but when
            // the current input has no filename and the input stack is
            // nested (inputNr > 1) upstream falls back to the PARENT
            // input's location — entity-content errors are attributed to
            // the referencing document (HOSTILE-CALLBACKS C1/C2).
            let (fname_opt, fline, fcol) = self.tokenizer.input().error_context();
            let fname = fname_opt.map(|f| std::ffi::CString::new(f).unwrap_or_default());
            let file_ptr = fname.as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null());
            let parent_context = self.tokenizer.input().depth() > 1
                && self.tokenizer.input().current_ref().filename().is_none();
            let line = if parent_context { fline as c_int } else { line };
            let col = if parent_context { fcol as c_int } else { col };
            let s1_ptr = s1.as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null());
            let s2_ptr = s2.as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null());
            let s3_ptr = s3.as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null());
            let window_ref = window.as_ref().map(|(w, caret)| (w.as_slice(), *caret));
            // UPSTREAM-PARITY (error.c xmlFormatError): the "cur input" tail
            // (current input's info + window after the parent window) — set
            // by the entity-loop raise (HOSTILE-FAILURE F2).
            let tail = self.cur_error_tail.take();
            let tail_ref = tail
                .as_ref()
                .map(|(l, w)| (*l, w.as_ref().map(|(wb, c)| (wb.as_slice(), *c))));
            let delivery = self.error_delivery();
            unsafe {
                crate::libxml2::xml::errors::raise_error_streamed(
                    self.ctxt as *mut c_void,
                    domain,
                    code,
                    level,
                    file_ptr,
                    line,
                    col,
                    s1_ptr,
                    s2_ptr,
                    s3_ptr,
                    int1,
                    msg_cstr.as_ptr(),
                    window_ref,
                    enc_bytes,
                    delivery,
                    tail_ref,
                );
            }
        }
    }

    /// Raise all errors recorded by the tokenizer during the last scan (in
    /// order — upstream raises them at their detection points).
    pub(crate) fn raise_pending_errors(&mut self) {
        let errors = self.tokenizer.take_errors();
        self.raise_error_infos(errors);
    }

    /// Raise the deferred diagnostics whose code is in `codes`, leaving the
    /// others queued for a later upstream point.
    pub(crate) fn raise_deferred_errors_matching(&mut self, codes: &[c_int]) {
        let errors = self.tokenizer.take_deferred_errors_matching(codes);
        self.raise_error_infos(errors);
    }

    /// Raise the diagnostics the tokenizer DEFERRED to a later point in the
    /// construct (see `XmlTokenizer::deferred_errors`). Upstream raises them
    /// inline, so the caller must invoke this at the upstream point —
    /// `xmlParseStartTag2` runs its duplicate-attribute scan after every
    /// attribute has been parsed.
    pub(crate) fn raise_deferred_errors(&mut self) {
        let errors = self.tokenizer.take_deferred_errors();
        self.raise_error_infos(errors);
    }

    /// Deliver a batch of tokenizer diagnostics in order.
    fn raise_error_infos(
        &mut self,
        errors: Vec<crate::libxml2::xml::parser::tokenizer::ErrorInfo>,
    ) {
        if errors.is_empty() {
            return;
        }
        // UPSTREAM-PARITY (parser.c, errors raised inline): a handler sees
        // `ctxt->input` at the error — PHP's php_libxml_ctx_error prints
        // `input->line`, the default xmlParserError prints the context of
        // `input->cur` — so publish each diagnostic's own position while it
        // is raised, then put the cursor back.
        let (sline, scol, spos) = self.tokenizer.input_mut().current_ref().pos();
        let published = !self.probe;
        for e in errors {
            if published {
                self.tokenizer
                    .input_mut()
                    .current()
                    .set_diagnostic_position(
                        e.byte_pos,
                        e.line.max(1) as usize,
                        e.col.max(1) as usize,
                    );
                unsafe { self.publish_input_window() };
            }
            self.raise_parser_error(
                e.domain,
                e.code,
                e.level,
                e.msg,
                e.str1,
                e.str2,
                e.str3,
                e.int1,
                e.line,
                e.col,
                e.window,
                e.enc_bytes,
            );
        }
        if published {
            self.tokenizer
                .input_mut()
                .current()
                .set_diagnostic_position(spos, sline, scol);
            unsafe { self.publish_input_window() };
        }
    }

    /// Flush the tokenizer's queued diagnostics with the C-visible cursor moved
    /// to each diagnostic's OWN byte position.
    ///
    /// Upstream raises inline, so a structured-error handler observes
    /// `input->cur` at the raise point. The push driver scans a whole construct
    /// and then flushes, so it has to reposition the published window per
    /// diagnostic (the oracle-shadow court's `! cb=error p=` markers pin this).
    /// The recursive parser keeps using [`Self::raise_pending_errors`]: it
    /// publishes no error-time window, so repositioning would be invisible work
    /// with a real risk of disturbing a later `sync_input_position`.
    pub(crate) fn flush_push_errors(&mut self) {
        let errors = self.tokenizer.take_errors();
        if errors.is_empty() {
            return;
        }
        let (sline, scol, spos) = self.tokenizer.input_mut().current_ref().pos();
        for e in &errors {
            self.tokenizer
                .input_mut()
                .current()
                .set_diagnostic_position(e.byte_pos, e.line.max(1) as usize, e.col.max(1) as usize);
            unsafe { self.publish_input_window() };
            self.raise_parser_error(
                e.domain,
                e.code,
                e.level,
                e.msg.clone(),
                e.str1.clone(),
                e.str2.clone(),
                e.str3.clone(),
                e.int1,
                e.line,
                e.col,
                e.window.clone(),
                e.enc_bytes,
            );
        }
        self.tokenizer
            .input_mut()
            .current()
            .set_diagnostic_position(spos, sline, scol);
        unsafe { self.publish_input_window() };
    }

    /// UPSTREAM-PARITY (parser.c xmlParserEntityCheck): the entity-expansion
    /// amplification guard. Every general-entity reference adds the referenced
    /// entity's expanded size plus XML_ENT_FIXED_COST to an accumulation slot
    /// and, once that exceeds XML_PARSER_ALLOWED_EXPANSION while the ratio to
    /// the consumed input exceeds the amplification factor (default
    /// XML_MAX_AMPLIFICATION_DEFAULT, or `xmlCtxtSetMaxAmplification`'s
    /// value), raises a fatal XML_ERR_RESOURCE_LIMIT — with no XML_PARSE_HUGE
    /// bypass (the guard is unconditional, matching 2.15). Lineage: SEC-0006
    /// (CVE-2014-3660, fix commit be2a7eda + regression fix 72a46a51), verified
    /// by the SECURITY-LIMITS court amplification sweep.
    ///
    /// `slot` is the accumulation target: for references nested inside an
    /// entity content scan it is the scanning entity's `expandedSize`
    /// (upstream: the current input's entity); for top-level document
    /// references it is NULL and `ctxt->sizeentcopy` is used. `consumed` is
    /// the current stream position after the reference (upstream
    /// `input->consumed + (cur - base)`).
    ///
    /// Returns `true` when the error was raised (caller must abort).
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt`; `slot`
    ///   must be NULL or a valid writable `c_ulong` accumulation slot
    ///   (typically the scanning entity's `expandedSize`).
    fn parser_entity_check(
        &mut self,
        extra: c_ulong,
        slot: *mut c_ulong,
        consumed: c_ulong,
    ) -> bool {
        const XML_PARSER_ALLOWED_EXPANSION: c_ulong = 1_000_000;
        const XML_ENT_FIXED_COST: c_ulong = 20;
        const XML_MAX_AMPLIFICATION_DEFAULT: c_ulong = 5;

        unsafe {
            let consumed = consumed.saturating_add((*self.ctxt).sizeentities);
            let target = if slot.is_null() {
                (*self.ctxt).sizeentcopy = (*self.ctxt)
                    .sizeentcopy
                    .saturating_add(extra)
                    .saturating_add(XML_ENT_FIXED_COST);
                (*self.ctxt).sizeentcopy
            } else {
                *slot = (*slot)
                    .saturating_add(extra)
                    .saturating_add(XML_ENT_FIXED_COST);
                *slot
            };
            let max_ampl = if (*self.ctxt).maxAmpl == 0 {
                XML_MAX_AMPLIFICATION_DEFAULT
            } else {
                (*self.ctxt).maxAmpl as c_ulong
            };
            if target > XML_PARSER_ALLOWED_EXPANSION
                && (target == c_ulong::MAX || target / max_ampl > consumed)
            {
                self.raise_error_now(
                    XML_FROM_PARSER,
                    XML_ERR_RESOURCE_LIMIT,
                    xmlErrorLevel::XML_ERR_FATAL as c_int,
                    "Maximum entity amplification factor exceeded, see ".to_string()
                        + "xmlCtxtSetMaxAmplification.\n",
                    None,
                    None,
                    None,
                    0,
                );
                return true;
            }
        }
        false
    }

    /// Raise an error at the tokenizer's current position.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn raise_error_now(
        &mut self,
        domain: c_int,
        code: c_int,
        level: c_int,
        msg: String,
        str1: Option<Vec<u8>>,
        str2: Option<Vec<u8>>,
        str3: Option<Vec<u8>>,
        int1: c_int,
    ) {
        self.refresh_window_for_entity_error();
        let (line, col, window) = self.tokenizer.capture_error_pos();
        self.raise_parser_error(
            domain, code, level, msg, str1, str2, str3, int1, line, col, window, None,
        );
    }

    /// Refresh the published ABI window before an error is delivered while an
    /// ENTITY sub-parse is active.
    ///
    /// Outside an entity sub-parse the driver refreshes the window at its step
    /// boundaries and `sync_input_position` refreshes it per SAX event, so this
    /// is a no-op (and, importantly, it must not clobber a `ctxt->input` that
    /// `sync_input_position` pointed at a pushed input). Inside
    /// `xmlCtxtParseEntity`'s content the entity cursor advances token by token
    /// through the element content loop, which the driver's step boundary does
    /// not see — an error there must still observe the entity position, exactly
    /// as upstream's inline raise does. The presence of a registered entity
    /// input (`inputTab[1]`) is precisely "an entity sub-parse is active".
    fn refresh_window_for_entity_error(&mut self) {
        unsafe {
            let ctxt = &mut *self.ctxt;
            if ctxt.inputTab.is_null() || ctxt.inputMax < 2 {
                return;
            }
            if (*ctxt.inputTab.add(1)).is_null() {
                return;
            }
            self.publish_input_window();
        }
    }

    /// Raise an error attributed to a specific byte position (e.g. the
    /// start of a token).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn raise_error_at(
        &mut self,
        domain: c_int,
        code: c_int,
        level: c_int,
        msg: String,
        str1: Option<Vec<u8>>,
        str2: Option<Vec<u8>>,
        str3: Option<Vec<u8>>,
        int1: c_int,
        byte_pos: usize,
    ) {
        self.tokenizer.record_error_at(
            domain, code, level, msg, str1, str2, str3, int1, byte_pos, None,
        );
        self.raise_pending_errors();
    }

    /// Select the generic delivery for a parser error: a custom SAX `error`
    /// slot is called directly (upstream `channel(data, msg)` path), while
    /// the default/legacy handlers route through the fragment stream.
    ///
    /// # Safety
    ///
    /// - `self.ctxt` must be a valid, initialized `_xmlParserCtxt` whose
    ///   `sax` is a valid `_xmlSAXHandler`; the `error` slot is read to
    ///   choose the delivery, and `userData` is captured for the custom
    ///   callback.
    fn error_delivery(&self) -> crate::libxml2::xml::errors::GenericDelivery {
        unsafe { crate::libxml2::xml::errors::parser_delivery(self.ctxt) }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Utility helpers
    // ─────────────────────────────────────────────────────────────────────────

    /// SAX callback name pointer: with `dictNames` the parser hands the
    /// callback the dict-interned string (upstream `xmlParseQNameHashed` /
    /// `xmlParseEndTag2` return the document-dictionary pointer), so
    /// consumers that compare name POINTERS — lxml's `_MultiTagMatcher`
    /// (iterparse/iterwalk `tag=...`) interns its tags with `xmlDictLookup`
    /// on the same dictionary and requires pointer identity — match. Falls
    /// back to a fresh NUL-terminated copy when the dictionary is
    /// unavailable.
    ///
    /// # Safety
    ///
    /// - `name` is a caller-owned byte slice live for the call; the returned
    ///   pointer is valid for the duration of the SAX callback (dict-owned or
    ///   leaked copy).
    unsafe fn sax_name_cstr(&self, name: &[u8]) -> *const xmlChar {
        unsafe {
            let ctxt = self.ctxt;
            if (*ctxt).dictNames != 0 && !(*ctxt).dict.is_null() && !name.is_empty() {
                let interned = crate::libxml2::abi::exports_xml2::xmlDictLookup(
                    (*ctxt).dict,
                    name.as_ptr() as *const xmlChar,
                    name.len() as c_int,
                );
                if !interned.is_null() {
                    return interned;
                }
            }
            Self::vec_to_cstr_null(name)
        }
    }

    /// Convert a byte slice to a null-terminated C string pointer.
    /// The returned pointer is valid until the backing memory is freed.
    ///
    /// The buffer is allocated through the C ALLOCATOR (xmlMallocImpl) so it
    /// can be released with `xmlFreeImpl` (and honours xmlMemSetup hooks). The
    /// previous Rust-Vec + forget variant leaked permanently — its capacity
    /// was lost, so it could never be reclaimed (ASan fuzz: one buffer per SAX
    /// event / element). Callers that do not transfer ownership MUST free the
    /// result.
    fn vec_to_cstr_null(data: &[u8]) -> *const xmlChar {
        if data.is_empty() {
            return ptr::null();
        }
        // SAFETY: xmlMallocImpl mirrors malloc; the buffer is written below
        // inside its own unsafe block.
        let ptr =
            unsafe { crate::libxml2::abi::allocator::xmlMallocImpl(data.len() + 1) } as *mut u8;
        if ptr.is_null() {
            return ptr::null();
        }
        unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
            *ptr.add(data.len()) = 0;
        }
        ptr as *const xmlChar
    }

    /// Convert a byte slice to a null-terminated C string pointer, preserving
    /// an EMPTY slice as a non-NULL single NUL byte.
    ///
    /// UPSTREAM-PARITY (parser.c xmlParsePubidLiteral/xmlParseSystemLiteral):
    /// a quoted `PUBLIC ""` / `SYSTEM ""` literal yields an allocated empty
    /// string, never NULL — DOMEntity::$publicId/$systemId distinguish the
    /// empty literal from an absent id.
    fn vec_to_cstr_keep_empty(data: &[u8]) -> *const xmlChar {
        // Allocate through the C allocator (empty => single NUL byte); the
        // caller owns the result and releases it with xmlFreeImpl (Phase 16
        // ASan fuzz fix: the Rust-Vec + forget variant leaked permanently).
        let ptr =
            unsafe { crate::libxml2::abi::allocator::xmlMallocImpl(data.len() + 1) } as *mut u8;
        if ptr.is_null() {
            return ptr::null();
        }
        unsafe {
            if !data.is_empty() {
                core::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
            }
            *ptr.add(data.len()) = 0;
        }
        ptr as *const xmlChar
    }

    /// Convert a byte slice to a mutable null-terminated C string pointer.
    fn vec_to_cstr(data: &[u8]) -> *mut xmlChar {
        if data.is_empty() {
            return ptr::null_mut();
        }
        // C-allocator owned buffer; caller releases with xmlFreeImpl (Phase 16
        // ASan fuzz fix: the Rust-Vec + forget variant leaked permanently).
        let ptr =
            unsafe { crate::libxml2::abi::allocator::xmlMallocImpl(data.len() + 1) } as *mut u8;
        if ptr.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
            *ptr.add(data.len()) = 0;
        }
        ptr as *mut xmlChar
    }

    /// Extract external ID and system ID from content after the root element name.
    fn extract_external_id(content: &[u8]) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        let content = content.trim_ascii_start();

        // Check for PUBLIC
        if content.len() > 6 && content[..6].eq_ignore_ascii_case(b"PUBLIC") {
            let after = content[6..].trim_ascii_start();
            // Skip the public ID literal
            if after.is_empty() || (after[0] != b'"' && after[0] != b'\'') {
                return (None, None);
            }
            let quote = after[0];
            let end = match after[1..].iter().position(|&b| b == quote) {
                Some(p) => p + 1,
                None => return (None, None),
            };
            let pub_id = Some(after[1..end].to_vec());
            let rest = after[end + 1..].trim_ascii_start();

            // Skip the system ID literal
            if rest.is_empty() || (rest[0] != b'"' && rest[0] != b'\'') {
                return (pub_id, None);
            }
            let sys_quote = rest[0];
            let sys_end = match rest[1..].iter().position(|&b| b == sys_quote) {
                Some(p) => p + 1,
                None => return (pub_id, None),
            };
            let sys_id = Some(rest[1..sys_end].to_vec());
            return (pub_id, sys_id);
        }

        // Check for SYSTEM
        if content.len() > 6 && content[..6].eq_ignore_ascii_case(b"SYSTEM") {
            let after = content[6..].trim_ascii_start();
            if after.is_empty() || (after[0] != b'"' && after[0] != b'\'') {
                return (None, None);
            }
            let quote = after[0];
            let sys_end = match after[1..].iter().position(|&b| b == quote) {
                Some(p) => p + 1,
                None => return (None, None),
            };
            let sys_id = Some(after[1..sys_end].to_vec());
            return (None, sys_id);
        }

        (None, None)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Free functions
// ─────────────────────────────────────────────────────────────────────────────

/// Check whether a Unicode codepoint is a valid XML character.
const fn is_valid_xml_char(codepoint: u32) -> bool {
    matches!(
        codepoint,
        0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF
    )
}

/// Helper trait to trim ASCII whitespace from byte slices.
#[allow(dead_code)]
trait TrimAscii {
    fn trim_ascii_start(&self) -> &[u8];
}

impl TrimAscii for [u8] {
    fn trim_ascii_start(&self) -> &[u8] {
        let start = self
            .iter()
            .position(|&b| !b.is_ascii_whitespace())
            .unwrap_or(self.len());
        &self[start..]
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// DTD internal-subset scanning helpers
// ─────────────────────────────────────────────────────────────────────────────

/// Trim leading and trailing ASCII whitespace.
/// The bytes of external general entity `ent`, loaded in a context of its
/// own (`load_external_general_entity`) from `ent->URI`, the system ID
/// resolved at declaration, which is what xmlParseReference hands
/// xmlParseExternalEntityPrivate (libxml2 2.9.14). An entity declared
/// without one (not through xmlSAX2EntityDecl) loads its system ID when that
/// is a URI reference. `Ok(None)` when it cannot be loaded; `Err(())` when
/// there is neither a URI nor a public ID, xmlParseExternalEntityPrivate's
/// XML_ERR_INTERNAL_ERROR ("Entity '...' failed to parse").
///
/// # Safety
///
/// `ent` must be a live `_xmlEntity`; `ctxt` NULL or a live parser context.
unsafe fn load_general_entity(
    ent: *mut _xmlEntity,
    ctxt: *mut _xmlParserCtxt,
) -> Result<Option<Vec<u8>>, ()> {
    unsafe {
        let mut url = (*ent).URI;
        if url.is_null() && !(*ent).SystemID.is_null() {
            let sys = std::ffi::CStr::from_ptr((*ent).SystemID.cast()).to_bytes();
            if crate::port::uri::parse_uri(sys).is_some() {
                url = (*ent).SystemID.cast_mut();
            }
        }
        if url.is_null() && (*ent).ExternalID.is_null() {
            return Err(());
        }
        Ok(
            crate::libxml2::abi::exports_parser::load_external_general_entity(
                url as *const c_char,
                (*ent).ExternalID as *const c_char,
                ctxt,
            ),
        )
    }
}

fn trim_ascii(s: &[u8]) -> &[u8] {
    let start = s
        .iter()
        .position(|&b| !b.is_ascii_whitespace())
        .unwrap_or(s.len());
    let end = s
        .iter()
        .rposition(|&b| !b.is_ascii_whitespace())
        .map(|i| i + 1)
        .unwrap_or(start);
    &s[start..end]
}

/// Find a sub-sequence; returns the byte offset or None.
fn find_subseq(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// XML NameStartChar test over raw DTD-subset bytes (upstream
/// `xmlIsNameStartChar`). Non-ASCII bytes are accepted loosely because the
/// subset scan works on the declared encoding's bytes; ASCII follows the XML
/// grammar exactly.
const fn dtd_name_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b':' || b >= 0x80
}

/// XML NameChar test over raw DTD-subset bytes (upstream `xmlIsNameChar`).
const fn dtd_name_char(b: u8) -> bool {
    dtd_name_start(b) || b.is_ascii_digit() || b == b'-' || b == b'.'
}

/// Which markup declaration a truncated subset's LAST declaration is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DeclKind {
    Comment,
    Element,
    Entity,
    Other,
}

/// The trailing markup declaration of a subset when it was cut off by the end
/// of the input: `(kind, declaration body after `<!`, entity name)`.
///
/// `None` when the subset's last top-level `<!`/`<?` declaration is complete
/// (`find_decl_end` found its `>`), which is the case upstream reports with the
/// XML_ERR_INT_SUBSET_NOT_FINISHED wrapper alone (`doctype-unterminated`).
fn last_truncated_declaration(subset: &[u8]) -> Option<(DeclKind, &[u8], Option<&[u8]>)> {
    let start = subset
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w == b"<!")
        .map(|(i, _)| i)
        .next_back()?;
    let body = &subset[start + 2..];
    if find_decl_end(body).is_some() {
        return None;
    }
    if body.starts_with(b"--") {
        return Some((DeclKind::Comment, body, None));
    }
    if body.starts_with(b"ELEMENT") {
        return Some((DeclKind::Element, body, None));
    }
    if body.starts_with(b"ENTITY") {
        // The entity name, for upstream's "entity %s not terminated".
        let after = trim_ascii(&body[b"ENTITY".len()..]);
        let after = if after.first() == Some(&b'%') {
            trim_ascii(&after[1..])
        } else {
            after
        };
        let len = after.iter().take_while(|&&b| dtd_name_char(b)).count();
        return Some((DeclKind::Entity, body, Some(&after[..len])));
    }
    Some((DeclKind::Other, body, None))
}

/// Length of a leading XML Name (DTD-subset bytes).
fn cp_name_len(s: &[u8]) -> usize {
    let mut it = s.iter();
    match it.next() {
        Some(&b) if dtd_name_start(b) => {}
        _ => return 0,
    }
    1 + it.take_while(|&&b| dtd_name_char(b)).count()
}

/// Find the closing `>` of a markup declaration, honoring quoted strings.
fn find_decl_end(s: &[u8]) -> Option<usize> {
    let mut in_quote: u8 = 0;
    for (i, &b) in s.iter().enumerate() {
        if in_quote != 0 {
            if b == in_quote {
                in_quote = 0;
            }
            continue;
        }
        if b == b'\'' || b == b'"' {
            in_quote = b;
        } else if b == b'>' {
            return Some(i);
        }
    }
    None
}

/// Skip ASCII whitespace.
const fn skip_ws(s: &[u8], idx: &mut usize) {
    while *idx < s.len() && s[*idx].is_ascii_whitespace() {
        *idx += 1;
    }
}

/// Read an XML Name; returns the slice and advances `idx`.
fn read_name<'a>(s: &'a [u8], idx: &mut usize) -> &'a [u8] {
    let start = *idx;
    while *idx < s.len() {
        let b = s[*idx];
        if b.is_ascii_alphanumeric()
            || b == b'_'
            || b == b':'
            || b == b'-'
            || b == b'.'
            || b >= 0x80
        {
            *idx += 1;
        } else {
            break;
        }
    }
    &s[start..*idx]
}

/// Apply an occurrence suffix (`?`, `*`, `+`) to a content-model node.
///
/// # Safety
///
/// - `node` must be NULL or a valid, non-const `_xmlElementContent` whose
///   `ocur` field is written; `s` is a caller-owned byte slice; `idx` is a
///   valid writable index into `s`.
fn apply_occurrence(
    node: *mut crate::libxml2::abi::structs::_xmlElementContent,
    s: &[u8],
    idx: &mut usize,
) {
    if node.is_null() {
        return;
    }
    skip_ws(s, idx);
    if *idx >= s.len() {
        return;
    }
    let ocur = match s[*idx] {
        b'?' => {
            crate::libxml2::abi::types::xmlElementContentOccur::XML_ELEMENT_CONTENT_OPT as c_int
        }
        b'*' => {
            crate::libxml2::abi::types::xmlElementContentOccur::XML_ELEMENT_CONTENT_MULT as c_int
        }
        b'+' => {
            crate::libxml2::abi::types::xmlElementContentOccur::XML_ELEMENT_CONTENT_PLUS as c_int
        }
        _ => return,
    };
    *idx += 1;
    unsafe {
        (*node).ocur = ocur;
    }
}

/// Read a quoted string (double or single). Returns the unquoted content or None.
/// The absolute byte after the closing quote of `lit`, a literal inside the
/// declaration body `decl_args`, which ends at the declaration's `>`
/// (`decl_end_abs`). `None` when `lit` is not inside it (a parameter-entity
/// reference was expanded into the declaration).
fn literal_end(decl_args: &[u8], lit: &[u8], decl_end_abs: Option<usize>) -> Option<usize> {
    let end = decl_end_abs?;
    let start = decl_args.as_ptr() as usize;
    let args_end = start + decl_args.len();
    let lit_start = lit.as_ptr() as usize;
    let after = lit_start + lit.len() + 1;
    (lit_start >= start && after <= args_end).then(|| end - (args_end - after))
}

fn read_quoted(s: &[u8]) -> Option<&[u8]> {
    let s = trim_ascii(s);
    if s.len() < 2 {
        return None;
    }
    let q = s[0];
    if q != b'\'' && q != b'"' {
        return None;
    }
    let end = s[1..].iter().position(|&b| b == q)?;
    Some(&s[1..1 + end])
}

/// libxml2 2.9.14 parser.c `xmlAttrNormalizeSpace`: leading and trailing
/// spaces dropped, each inner run of spaces made one.
fn attr_normalize_space(v: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len());
    let mut i = 0;
    while i < v.len() && v[i] == 0x20 {
        i += 1;
    }
    while i < v.len() {
        if v[i] == 0x20 {
            while i < v.len() && v[i] == 0x20 {
                i += 1;
            }
            if i < v.len() {
                out.push(0x20);
            }
        } else {
            out.push(v[i]);
            i += 1;
        }
    }
    out
}

/// libxml2 2.9.14's `ent->checked`, as an attribute value sets it: the
/// entity's text has been decoded once (xmlParseAttValueComplex). A
/// private bit of `flags`, past the ones 2.15 defines.
pub(crate) const XML_ENT_ATTR_CHECKED_2914: c_int = 1 << 6;

/// The value libxml2 2.9.14's `xmlParseDefaultDecl` stores for an ATTLIST
/// default (parser.c `xmlParseAttValueComplex`, `normalize` 0): tab, LF and
/// CR become spaces; character references and the predefined entities are
/// replaced, except that a `&` (from `&#38;` or `&amp;`) is written `&#38;`
/// unless entities are substituted (`XML_PARSE_NOENT`); references to other
/// entities stay as written (see `decode_attlist_default` for those).
fn decode_attr_default(value: &[u8], noent: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len());
    let mut i = 0usize;
    while i < value.len() {
        let b = value[i];
        if b == b'&' {
            if let Some(semi) = value[i + 1..].iter().position(|&c| c == b';') {
                let inner = &value[i + 1..i + 1 + semi];
                let amp: &[u8] = if noent { b"&" } else { b"&#38;" };
                let replaced: Option<Vec<u8>> = if let Some(num) = inner.strip_prefix(b"#") {
                    let cp = match num.strip_prefix(b"x") {
                        Some(hex) => core::str::from_utf8(hex)
                            .ok()
                            .and_then(|h| u32::from_str_radix(h, 16).ok()),
                        None => core::str::from_utf8(num).ok().and_then(|d| d.parse().ok()),
                    };
                    cp.filter(|&c| is_valid_xml_char(c))
                        .and_then(char::from_u32)
                        .map(|ch| {
                            if ch == '&' {
                                amp.to_vec()
                            } else {
                                ch.encode_utf8(&mut [0u8; 4]).as_bytes().to_vec()
                            }
                        })
                } else {
                    match inner {
                        b"amp" => Some(amp.to_vec()),
                        b"lt" => Some(b"<".to_vec()),
                        b"gt" => Some(b">".to_vec()),
                        b"quot" => Some(b"\"".to_vec()),
                        b"apos" => Some(b"'".to_vec()),
                        _ => None,
                    }
                };
                if let Some(r) = replaced {
                    out.extend_from_slice(&r);
                    i += semi + 2;
                    continue;
                }
            }
        }
        out.push(if matches!(b, b'\t' | b'\n' | b'\r') {
            b' '
        } else {
            b
        });
        i += 1;
    }
    out
}

/// Find the notation introduced by `NDATA` in an external entity declaration.
///
/// Returns `(has_ndata, notation)`. `has_ndata` is true whenever a standalone
/// `NDATA` keyword is present (even with no following name — DOMEntity_fields
/// tolerates the empty form as an empty notation); the notation name, when
/// present, is returned in the second element. Tokens inside quoted literals
/// (public/system ids) are skipped so an occurrence of the substring `NDATA`
/// inside a URI is not misread.
fn find_ndata_notation(s: &[u8]) -> (bool, Option<&[u8]>) {
    let mut i = 0usize;
    let n = s.len();
    while i < n {
        while i < n && (s[i] as char).is_ascii_whitespace() {
            i += 1;
        }
        if i >= n {
            break;
        }
        if s[i] == b'\'' || s[i] == b'"' {
            // Skip the whole quoted literal (ids may contain spaces/NDATA).
            let q = s[i];
            i += 1;
            while i < n && s[i] != q {
                i += 1;
            }
            i = (i + 1).min(n);
            continue;
        }
        let start = i;
        while i < n && !(s[i] as char).is_ascii_whitespace() && s[i] != b'\'' && s[i] != b'"' {
            i += 1;
        }
        if i == start {
            i += 1;
            continue;
        }
        let tok = &s[start..i];
        if tok.eq_ignore_ascii_case(b"NDATA") {
            // The next token (if any) is the notation name.
            let mut j = i;
            while j < n && (s[j] as char).is_ascii_whitespace() {
                j += 1;
            }
            if j >= n || s[j] == b'\'' || s[j] == b'"' {
                return (true, None);
            }
            let ns = j;
            while j < n && !(s[j] as char).is_ascii_whitespace() && s[j] != b'\'' && s[j] != b'"' {
                j += 1;
            }
            return (true, Some(&s[ns..j]));
        }
    }
    (false, None)
}

/// Split `PUBLIC "pub" "sys"` or `SYSTEM "sys"` into the two quoted parts.
fn split_two_quoted(s: &[u8]) -> (Option<&[u8]>, Option<&[u8]>) {
    let s = trim_ascii(s);
    let mut rest = s;
    let mut first: Option<&[u8]> = None;
    let mut second: Option<&[u8]> = None;
    while !rest.is_empty() {
        let rest_t = trim_ascii(rest);
        if rest_t.is_empty() {
            break;
        }
        // Skip an optional keyword (PUBLIC/SYSTEM).
        if rest_t[0].is_ascii_alphabetic() {
            let kw_len = rest_t
                .iter()
                .position(|&b| b.is_ascii_whitespace())
                .unwrap_or(rest_t.len());
            rest = trim_ascii(&rest_t[kw_len..]);
            continue;
        }
        if rest_t[0] == b'\'' || rest_t[0] == b'"' {
            let q = rest_t[0];
            let end = rest_t[1..].iter().position(|&b| b == q);
            match end {
                Some(e) => {
                    if first.is_none() {
                        first = Some(&rest_t[1..1 + e]);
                    } else {
                        second = Some(&rest_t[1..1 + e]);
                    }
                    rest = trim_ascii(&rest_t[1 + e + 1..]);
                }
                None => break,
            }
            continue;
        }
        break;
    }
    (first, second)
}

/// Parse an attribute type: `CDATA | ID | IDREF | IDREFS | ENTITY | ENTITIES |
/// NMTOKEN | NMTOKENS | NOTATION (...) | (a | b | c)`.
///
/// Returns `(type, enumeration_tree, consumed_bytes)`.
fn parse_attr_type(
    s: &[u8],
) -> (
    c_int,
    *mut crate::libxml2::abi::structs::_xmlEnumeration,
    usize,
) {
    use crate::libxml2::abi::types::xmlAttributeType::*;
    let s = trim_ascii(s);
    let rest = s;
    let kw_len = rest
        .iter()
        .position(|&b| b.is_ascii_whitespace())
        .unwrap_or(rest.len());
    let kw = &rest[..kw_len];
    let simple = match kw {
        k if k.eq_ignore_ascii_case(b"CDATA") => Some(XML_ATTRIBUTE_CDATA as c_int),
        k if k.eq_ignore_ascii_case(b"ID") => Some(XML_ATTRIBUTE_ID as c_int),
        k if k.eq_ignore_ascii_case(b"IDREF") => Some(XML_ATTRIBUTE_IDREF as c_int),
        k if k.eq_ignore_ascii_case(b"IDREFS") => Some(XML_ATTRIBUTE_IDREFS as c_int),
        k if k.eq_ignore_ascii_case(b"ENTITY") => Some(XML_ATTRIBUTE_ENTITY as c_int),
        k if k.eq_ignore_ascii_case(b"ENTITIES") => Some(XML_ATTRIBUTE_ENTITIES as c_int),
        k if k.eq_ignore_ascii_case(b"NMTOKEN") => Some(XML_ATTRIBUTE_NMTOKEN as c_int),
        k if k.eq_ignore_ascii_case(b"NMTOKENS") => Some(XML_ATTRIBUTE_NMTOKENS as c_int),
        _ => None,
    };
    if let Some(t) = simple {
        return (t, ptr::null_mut(), kw_len);
    }
    if kw.eq_ignore_ascii_case(b"NOTATION") {
        let tail = &rest[kw_len..];
        let after = trim_ascii(tail);
        if after.starts_with(b"(") {
            // The blanks between the keyword and `(` are consumed too.
            let lead = kw_len + (tail.len() - after.len());
            let (tree, consumed) = parse_enumeration(after);
            return (XML_ATTRIBUTE_NOTATION as c_int, tree, lead + consumed);
        }
        return (XML_ATTRIBUTE_NOTATION as c_int, ptr::null_mut(), kw_len);
    }
    // Enumeration: (a | b | c)
    if rest.starts_with(b"(") {
        let (tree, consumed) = parse_enumeration(rest);
        return (XML_ATTRIBUTE_ENUMERATION as c_int, tree, consumed);
    }
    (XML_ATTRIBUTE_CDATA as c_int, ptr::null_mut(), kw_len)
}

/// Consume an attribute TYPE from the start of an ATTLIST body WITHOUT
/// building the enumeration chain (parse_attr_type minus the allocation);
/// returns the number of bytes consumed. Mirrors parse_attr_type's scan so
/// the defaults collector stays aligned with parse_attlist_decl.
fn skip_dtd_attr_type(s: &[u8]) -> usize {
    let s = trim_ascii(s);
    if s.starts_with(b"(") {
        // Enumeration: (a | b | c)
        let mut depth = 0usize;
        for (i, &b) in s.iter().enumerate() {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
        }
        return s.len();
    }
    let kw_len = s
        .iter()
        .position(|&b| b.is_ascii_whitespace())
        .unwrap_or(s.len());
    if s[..kw_len].eq_ignore_ascii_case(b"NOTATION") {
        let tail = &s[kw_len..];
        let after = trim_ascii(tail);
        if after.starts_with(b"(") {
            let lead = kw_len + (tail.len() - after.len());
            let mut depth = 0usize;
            for (i, &b) in after.iter().enumerate() {
                if b == b'(' {
                    depth += 1;
                } else if b == b')' {
                    depth -= 1;
                    if depth == 0 {
                        return lead + i + 1;
                    }
                }
            }
            return s.len();
        }
    }
    kw_len
}

/// Parse `( a | b | c )` into an enumeration chain.
///
/// # Safety
///
/// - `s` is a caller-owned byte slice, live for the call; the returned
///   `_xmlEnumeration` chain consists of zero-initialized nodes whose `name`
///   fields are `xml_strdup` allocations and whose `next` links are valid
///   (the last is NULL); the caller owns the chain.
fn parse_enumeration(s: &[u8]) -> (*mut crate::libxml2::abi::structs::_xmlEnumeration, usize) {
    let s = trim_ascii(s);
    if !s.starts_with(b"(") {
        return (ptr::null_mut(), 0);
    }
    let mut idx = 1usize;
    let mut head: *mut crate::libxml2::abi::structs::_xmlEnumeration = ptr::null_mut();
    let mut tail: *mut crate::libxml2::abi::structs::_xmlEnumeration = ptr::null_mut();
    loop {
        skip_ws(s, &mut idx);
        if idx >= s.len() {
            break;
        }
        if s[idx] == b')' {
            idx += 1;
            break;
        }
        if s[idx] == b'|' {
            idx += 1;
            continue;
        }
        let name = read_name(s, &mut idx);
        if name.is_empty() {
            break;
        }
        let node = unsafe {
            crate::libxml2::abi::allocator::xmlMallocZero(size_of::<
                crate::libxml2::abi::structs::_xmlEnumeration,
            >()) as *mut crate::libxml2::abi::structs::_xmlEnumeration
        };
        if node.is_null() {
            break;
        }
        unsafe {
            (*node).name = crate::libxml2::xml::string::xml_strndup(name.as_ptr(), name.len());
        }
        if head.is_null() {
            head = node;
        } else {
            unsafe {
                (*tail).next = node;
            }
        }
        tail = node;
    }
    (head, idx)
}

/// Parse an attribute default: `#REQUIRED | #IMPLIED | #FIXED "v" | "v"`.
///
/// Returns `(def, default_value, consumed_bytes)` where `consumed_bytes` is
/// measured from the START of the (trimmed) input and covers the whole
/// default construct (keyword + required whitespace + quoted literal), so a
/// caller can continue parsing further attributes of the same `<!ATTLIST>`.
fn parse_attr_default(s: &[u8]) -> (c_int, Option<&[u8]>, usize) {
    use crate::libxml2::abi::types::xmlAttributeDefault::*;
    let s = trim_ascii(s);
    let rest = s;
    let kw_len = rest
        .iter()
        .position(|&b| b.is_ascii_whitespace())
        .unwrap_or(rest.len());
    let kw = &rest[..kw_len];
    if kw.eq_ignore_ascii_case(b"#REQUIRED") {
        return (XML_ATTRIBUTE_REQUIRED as c_int, None, kw_len);
    }
    if kw.eq_ignore_ascii_case(b"#IMPLIED") {
        return (XML_ATTRIBUTE_IMPLIED as c_int, None, kw_len);
    }
    if kw.eq_ignore_ascii_case(b"#FIXED") {
        let tail = &rest[kw_len..];
        let ws_skip = tail.len() - tail.trim_ascii_start().len();
        let after = &tail[ws_skip..];
        match read_quoted(after) {
            Some(v) => (
                XML_ATTRIBUTE_FIXED as c_int,
                Some(v),
                kw_len + ws_skip + v.len() + 2,
            ),
            None => (XML_ATTRIBUTE_FIXED as c_int, None, kw_len),
        }
    } else {
        // Bare quoted default value (no #keyword): upstream xmlParseDefaultDecl
        // returns XML_ATTRIBUTE_NONE with the value — NOT #IMPLIED (which is
        // only produced by the explicit keyword). The DTD dumper prints
        // ` CDATA "default title"`, never ` #IMPLIED "default title"`.
        match read_quoted(rest) {
            Some(v) => (XML_ATTRIBUTE_NONE as c_int, Some(v), v.len() + 2),
            None => (XML_ATTRIBUTE_NONE as c_int, None, kw_len),
        }
    }
}

/// Build a NUL-terminated C string from a byte slice (helper for DTD parsing).
/// Percent-decode a URI path component (`%2F` -> `/`, `%20` -> space, ...);
/// malformed escapes are kept verbatim.
fn percent_decode_uri(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = hex_val(b[i + 1]);
            let l = hex_val(b[i + 2]);
            if let (Some(h), Some(l)) = (h, l) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Snprintf a content-model expression (upstream valid.c
/// `xmlSnprintfElementContent`): `(title , author)`, `(#PCDATA | a | b)*`, etc.
///
/// # SAFETY
///
/// - `content` must be NULL or a valid `_xmlElementContent` tree whose
///   `type_`/`ocur`/`name`/`prefix`/`c1`/`c2` fields are valid for a walk.
unsafe fn snprintf_element_content(
    content: *mut crate::libxml2::abi::structs::_xmlElementContent,
    englob: bool,
) -> String {
    use crate::libxml2::abi::types::xmlElementContentOccur::*;
    use crate::libxml2::abi::types::xmlElementContentType::*;
    let mut out = String::new();
    unsafe fn walk(
        out: &mut String,
        content: *mut crate::libxml2::abi::structs::_xmlElementContent,
        englob: bool,
    ) {
        if content.is_null() {
            return;
        }
        let c = unsafe { &*content };
        if englob {
            out.push('(');
        }
        match c.type_ {
            t if t == XML_ELEMENT_CONTENT_PCDATA as c_int => {
                out.push_str("#PCDATA");
            }
            t if t == XML_ELEMENT_CONTENT_ELEMENT as c_int => {
                if !c.prefix.is_null() {
                    out.push_str(&crate::libxml2::xml::string::xmlstr_to_string(c.prefix));
                    out.push(':');
                }
                if !c.name.is_null() {
                    out.push_str(&crate::libxml2::xml::string::xmlstr_to_string(c.name));
                }
            }
            t if t == XML_ELEMENT_CONTENT_SEQ as c_int || t == XML_ELEMENT_CONTENT_OR as c_int => {
                let c1_is_group = !c.c1.is_null()
                    && ((*(c.c1)).type_ == XML_ELEMENT_CONTENT_SEQ as c_int
                        || (*(c.c1)).type_ == XML_ELEMENT_CONTENT_OR as c_int);
                walk(out, c.c1, c1_is_group);
                out.push_str(if c.type_ == XML_ELEMENT_CONTENT_SEQ as c_int {
                    " , "
                } else {
                    " | "
                });
                let c2_is_group = !c.c2.is_null()
                    && (((*(c.c2)).type_ == XML_ELEMENT_CONTENT_OR as c_int
                        || (*(c.c2)).type_ == XML_ELEMENT_CONTENT_SEQ as c_int)
                        || ((*(c.c2)).ocur != XML_ELEMENT_CONTENT_ONCE as c_int
                            && (*(c.c2)).type_ != XML_ELEMENT_CONTENT_ELEMENT as c_int));
                walk(out, c.c2, c2_is_group);
            }
            _ => {}
        }
        if englob {
            out.push(')');
        }
        match c.ocur {
            t if t == XML_ELEMENT_CONTENT_OPT as c_int => out.push('?'),
            t if t == XML_ELEMENT_CONTENT_MULT as c_int => out.push('*'),
            t if t == XML_ELEMENT_CONTENT_PLUS as c_int => out.push('+'),
            _ => {}
        }
    }
    walk(&mut out, content, englob);
    out
}

/// Snprintf the "got" children list of an element (upstream valid.c
/// `xmlSnprintfElements`): blank text is skipped, elements print (qualified)
/// names, non-blank text/CDATA/entity references print `CDATA`, and every
/// printed token is followed by a space when a sibling follows.
///
/// # SAFETY
///
/// - `first` must be NULL or the first child of a valid node list whose
///   `next` links are valid; `name`/`ns`/`content` of the visited nodes must
///   be valid per node type.
unsafe fn snprintf_children_list(first: *mut crate::libxml2::abi::structs::_xmlNode) -> String {
    let mut out = String::new();
    out.push('(');
    let mut cur = first;
    while !cur.is_null() {
        let c = unsafe { &*cur };
        match c.type_ {
            t if t == crate::libxml2::abi::types::xmlElementType::XML_ELEMENT_NODE as c_int => {
                if !c.ns.is_null() && !(*(c.ns)).prefix.is_null() {
                    out.push_str(&crate::libxml2::xml::string::xmlstr_to_string(
                        (*(c.ns)).prefix,
                    ));
                    out.push(':');
                }
                if !c.name.is_null() {
                    out.push_str(&crate::libxml2::xml::string::xmlstr_to_string(c.name));
                }
                if !c.next.is_null() {
                    out.push(' ');
                }
            }
            t if t == crate::libxml2::abi::types::xmlElementType::XML_TEXT_NODE as c_int => {
                let blank = if c.content.is_null() {
                    true
                } else {
                    let s = crate::libxml2::xml::string::xmlstr_to_string(c.content);
                    s.trim().is_empty()
                };
                if !blank {
                    out.push_str("CDATA");
                    if !c.next.is_null() {
                        out.push(' ');
                    }
                }
            }
            t if t
                == crate::libxml2::abi::types::xmlElementType::XML_CDATA_SECTION_NODE as c_int
                || t == crate::libxml2::abi::types::xmlElementType::XML_ENTITY_REF_NODE
                    as c_int =>
            {
                out.push_str("CDATA");
                if !c.next.is_null() {
                    out.push(' ');
                }
            }
            _ => {}
        }
        cur = c.next;
    }
    out.push(')');
    out
}

/// Upstream `areBlanks` step 3 (parser.c 2.15.3): the DTD content model of the
/// element currently open in `ctxt`, or `None` when no declaration applies.
///
/// The lookup mirrors upstream exactly:
///
/// ```c
/// if (ctxt->myDoc != NULL) {
///     xmlElementPtr elemDecl = NULL;
///     xmlDocPtr doc = ctxt->myDoc;
///     const xmlChar *prefix = NULL;
///     if (ctxt->node->ns) prefix = ctxt->node->ns->prefix;
///     if (doc->intSubset != NULL)
///         elemDecl = xmlHashLookup2(doc->intSubset->elements,
///                                   ctxt->node->name, prefix);
///     if ((elemDecl == NULL) && (doc->extSubset != NULL))
///         elemDecl = xmlHashLookup2(doc->extSubset->elements,
///                                   ctxt->node->name, prefix);
///     ...
/// }
/// ```
///
/// # Safety
///
/// - `ctxt` must be a valid, initialized `_xmlParserCtxt`; `node` must be NULL
///   or a valid `_xmlNode` whose `ns` link (if any) is valid.
unsafe fn dtd_element_content_type(
    ctxt: *mut _xmlParserCtxt,
    node: *mut _xmlNode,
) -> Option<c_int> {
    unsafe {
        let doc = (*ctxt).myDoc;
        if doc.is_null() {
            return None;
        }
        let prefix: *const xmlChar = {
            let ns = (*node).ns;
            if ns.is_null() {
                ptr::null()
            } else {
                (*ns).prefix
            }
        };
        let name = (*node).name;
        if name.is_null() {
            return None;
        }
        let mut decl: *mut c_void = ptr::null_mut();
        let int_subset = (*doc).intSubset;
        if !int_subset.is_null() && !(*int_subset).elements.is_null() {
            decl = crate::libxml2::xml::hash::hash_lookup2(
                (*int_subset).elements as *mut crate::libxml2::xml::hash::HashTable,
                name,
                prefix,
            );
        }
        if decl.is_null() {
            let ext_subset = (*doc).extSubset;
            if !ext_subset.is_null() && !(*ext_subset).elements.is_null() {
                decl = crate::libxml2::xml::hash::hash_lookup2(
                    (*ext_subset).elements as *mut crate::libxml2::xml::hash::HashTable,
                    name,
                    prefix,
                );
            }
        }
        if decl.is_null() {
            return None;
        }
        Some((*(decl as *mut crate::libxml2::abi::structs::_xmlElement)).etype as c_int)
    }
}
