// Derived from libxml2 2.15.3 SAX2.c and tree.c, through libxml-rs 0.1.0-alpha.60 src/xml/sax/default.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! Default SAX2 handler — builds a DOM tree from SAX events (§20, §85 Phase 3).
//!
//! These are the default implementations that populate a `_xmlSAXHandler` when
//! `xmlSAX2InitDefaultSAXHandler` is called. They reconstruct the document tree
//! from the sequence of SAX callbacks, mirroring the upstream behavior of
//! `xmlSAX2DefaultSAXHandler` / `xmlSAX2*` functions in libxml2's `SAX2.c`.
//!
//! # Upstream contract
//!
//! The parity target is the SAX2 default-handler path of libxml2 2.15.3
//! (`SRC-LIBXML2-2.15.0-SAX2-C`). A consumer that installs the default SAX
//! handler and feeds it events must see the same tree topology that upstream
//! builds: element/attribute/namespace wiring, entity substitution, text
//! compaction, and the namespace-declaration list all come from these
//! handlers.
//!
//! # Architecture
//!
//! The parser context (`_xmlParserCtxt`) is stored as `userData` (the `ctx`
//! pointer passed to every SAX callback). The default handlers use this context to:
//!
//! - Access the document being built (`myDoc`)
//! - Manage the element stack (`nodeTab`, `nodeNr`, `nodeMax`)
//! - Access the current element (`node`)
//!
//! # UPSTREAM-PARITY
//!
//! These functions correspond to the `xmlSAX2*` function family in upstream
//! libxml2 (`SAX2.c`), which are the default SAX2 handlers installed by
//! `xmlSAX2InitDefaultSAXHandler`.
//!
//! # Historical quirks & epochs
//!
//! The namespace-aware SAX2 callback surface became the default parser path
//! in the 2.5 era (HISTORY.md); since then the tree-building contract has
//! been stable through 2.15.3. R-000147 (11.1-L) established that the
//! tree namespace model is populated here — the handler must resolve
//! attribute prefixes against the parser namespace scope, never against the
//! node current tree state.
//!
//! # Proving courts
//!
//! The PARSER, TREE-STRUCTURE and CALLBACK court families exercise this
//! surface; the CLI-XMLLINT corpus (47 byte-identical cases) builds trees
//! through the default handlers, and the callback-family probe requires
//! byte-identical handler-slot patterns against the oracle DSO.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to build attributes/namespaces directly from
//! the element properties when handling StartElementNS. R-000147 proved the
//! prefix resolution must consult the parser namespace scope (ancestor
//! declarations), not the partially-built node — otherwise
//! namespace-declaration order and undefined-prefix behavior diverge from
//! the oracle and the CLI corpus regresses.

#![allow(non_snake_case)]

use core::ffi::c_void;
use core::ptr;
use std::os::raw::{c_char, c_int, c_uint};

use crate::libxml2::abi::allocator;
use crate::libxml2::abi::callbacks::*;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlChar;
use crate::libxml2::abi::types::xmlDocProperties::{
    XML_DOC_DTDVALID, XML_DOC_NSVALID, XML_DOC_WELLFORMED,
};
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::abi::types::{
    XML_ERR_INTERNAL_ERROR, XML_ERR_RESOURCE_LIMIT, XML_MAX_HUGE_LENGTH, XML_MAX_TEXT_LENGTH,
    XML_PARSE_BIG_LINES, XML_PARSE_COMPACT, XML_PARSE_HUGE,
};
use crate::libxml2::xml::tree;

/// Default SAX2 handlers that build a DOM tree from SAX events.
pub(crate) mod default_sax_handler {
    use super::*;

    // ═══════════════════════════════════════════════════════════════════════
    // Helper: extract the parser context from the SAX user data pointer
    // ═══════════════════════════════════════════════════════════════════════

    /// Extract the parser context from the SAX callback `ctx` pointer.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt` that was passed
    ///   as `userData` to the SAX handler.
    /// - The caller must ensure the context is still alive and valid.
    const unsafe fn ctxt_from_ctx(ctx: *mut c_void) -> *mut _xmlParserCtxt {
        ctx as *mut _xmlParserCtxt
    }

    /// UPSTREAM-PARITY (SAX2.c, libxml2 2.9.14): the handler validates as
    /// it builds when the parse validates, the document is well-formed so
    /// far and it has an internal subset.
    ///
    /// # Safety
    ///
    /// `c.myDoc` is NULL or a live document.
    unsafe fn validating(c: &_xmlParserCtxt) -> bool {
        c.html == 0
            && c.validate != 0
            && c.wellFormed != 0
            && !c.myDoc.is_null()
            && unsafe { !(*c.myDoc).intSubset.is_null() }
    }

    /// `vctxt.flags` bit set once the DTD has been finished and the root
    /// checked (libxml2 2.9.14 `finishDtd == XML_CTXT_FINISH_DTD_1`).
    const VCTXT_DTD_VALIDATED: c_uint = 1;

    /// UPSTREAM-PARITY (SAX2.c xmlSAX2AttributeNs, libxml2 2.9.14): a
    /// validating parse checks each attribute against its declaration (which
    /// registers IDs and IDREFs), with its value's entities substituted when
    /// the parse keeps references.
    ///
    /// # Safety
    ///
    /// `ctxt` is a live parser context; `node` and `attr` live nodes of its
    /// document; `value` points at `len` bytes.
    unsafe fn validate_attribute(
        ctxt: *mut _xmlParserCtxt,
        node: *mut _xmlNode,
        attr: *mut _xmlAttr,
        value: *const xmlChar,
        len: isize,
    ) {
        unsafe {
            let c = &mut *ctxt;
            let raw = core::slice::from_raw_parts(value, len.max(0) as usize);
            let mut dup: *mut xmlChar = ptr::null_mut();
            if c.replaceEntities == 0 && raw.contains(&b'&') {
                c.depth += 1;
                dup = crate::libxml2::abi::exports_string::xmlStringLenDecodeEntities(
                    ctxt,
                    value,
                    len as c_int,
                    1, // XML_SUBSTITUTE_REF
                    0,
                    0,
                    0,
                );
                c.depth -= 1;
            }
            if dup.is_null() {
                dup = crate::libxml2::abi::exports_xml2::xmlStrndup(value, len as c_int);
            }
            let vctxt = ptr::addr_of_mut!((*ctxt).vctxt);
            let ok = crate::libxml2::xml::validation::validate_one_attribute(
                vctxt, c.myDoc, node, attr, dup,
            );
            (*ctxt).valid &= ok;
            if !dup.is_null() {
                allocator::xmlFreeImpl(dup.cast());
            }
        }
    }

    /// UPSTREAM-PARITY (SAX2.c xmlSAX2StartElementNs, libxml2 2.9.14): at
    /// the first element a validating parse finishes the DTD
    /// (xmlValidateDtdFinal) and checks the root element's name.
    ///
    /// # Safety
    ///
    /// `ctxt` is a live parser context.
    unsafe fn validate_root_once(ctxt: *mut _xmlParserCtxt) {
        unsafe {
            let c = &mut *ctxt;
            if c.validate == 0 || c.vctxt.flags & VCTXT_DTD_VALIDATED != 0 {
                return;
            }
            let vctxt = ptr::addr_of_mut!((*ctxt).vctxt);
            let chk = crate::libxml2::xml::validation::validate_dtd_final(vctxt, (*ctxt).myDoc);
            if chk <= 0 {
                (*ctxt).valid = 0;
            }
            if chk < 0 {
                (*ctxt).wellFormed = 0;
            }
            let ok = crate::libxml2::xml::validation::validate_root(vctxt, (*ctxt).myDoc);
            (*ctxt).valid &= ok;
            (*ctxt).vctxt.flags |= VCTXT_DTD_VALIDATED;
        }
    }

    /// Current source line from the parser input (0 when unavailable).
    /// Current source line from the parser input, clamped to `USHRT_MAX`
    /// (0 when unavailable).
    ///
    /// UPSTREAM-PARITY (`SAX2.c`): every node-line assignment uses
    /// `(unsigned) ctxt->input->line < (unsigned) USHRT_MAX ? line : USHRT_MAX`
    /// — a negative line casts to a huge unsigned value and therefore also
    /// clamps. Truncating with `as u16` instead wraps the value, which breaks
    /// both `xmlGetLineNo` and `XML_PARSE_BIG_LINES` (the real line then lives
    /// in `node->psvi`).
    unsafe fn current_line(ctxt: *mut _xmlParserCtxt) -> u16 {
        // SAX2.c: lines are recorded only when `ctxt->linenumbers` is set
        // (an entity's chunk context leaves it clear: its nodes keep 0).
        if ctxt.is_null() || (*ctxt).input.is_null() || (*ctxt).linenumbers == 0 {
            return 0;
        }
        let l = (*(*ctxt).input).line;
        if (l as u32) < u32::from(u16::MAX) {
            l as u16
        } else {
            u16::MAX
        }
    }

    /// Raise a NON-fatal parser error at the current input position through
    /// the parser's generic/streamed error channel (upstream `xmlCtxtVErr`),
    /// used by the default tree-builder callbacks (e.g. the duplicate-ID
    /// report from SAX2 attribute registration, which upstream raises via
    /// `xmlAddID(&ctxt->vctxt, ...)` at the attribute's line).
    ///
    /// # Safety
    ///
    /// - `ctxt` must be a valid parser context; `msg` a valid C string.
    #[allow(clippy::too_many_arguments)]
    unsafe fn raise_ctxt_validity_error(
        ctxt: *mut _xmlParserCtxt,
        code: c_int,
        msg: *const c_char,
    ) {
        unsafe {
            let mut file_ptr: *const c_char = ptr::null();
            let mut line: c_int = 0;
            let mut col: c_int = 0;
            let mut window: Option<(Vec<u8>, usize)> = None;
            if !(*ctxt).input.is_null() {
                let inp = &*(*ctxt).input;
                file_ptr = inp.filename as *const c_char;
                line = inp.line;
                col = inp.col;
                if !inp.base.is_null()
                    && !inp.end.is_null()
                    && (inp.end as usize) >= (inp.base as usize)
                {
                    let len = inp.end.offset_from(inp.base) as usize;
                    let data = core::slice::from_raw_parts(inp.base, len);
                    let byte_pos = if !inp.cur.is_null() {
                        inp.cur.offset_from(inp.base) as usize
                    } else {
                        0
                    };
                    window = crate::libxml2::xml::parser::tokenizer::window_at_data(data, byte_pos);
                }
            }
            (*ctxt).nbErrors = (*ctxt).nbErrors.wrapping_add(1);
            let delivery = crate::libxml2::xml::errors::parser_delivery(ctxt);
            let window_ref = window.as_ref().map(|(w, caret)| (w.as_slice(), *caret));
            crate::libxml2::xml::errors::raise_error_streamed(
                ctxt as *mut c_void,
                crate::libxml2::abi::types::XML_FROM_VALID,
                code,
                crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_ERROR as c_int,
                file_ptr,
                line,
                col,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                0,
                msg,
                window_ref,
                None,
                delivery,
                None,
            );
        }
    }

    /// Raise a fatal parser error at the current input position through the
    /// parser's generic/streamed error channel (upstream `xmlFatalErr` ->
    /// `xmlCtxtErr`), the way the default tree-builder callbacks report a
    /// resource limit or an internal invariant violation.
    ///
    /// UPSTREAM-PARITY (`xmlCtxtVErr`): a fatal (or catastrophic) error sets
    /// `errNo`, clears `wellFormed`, bumps `nbErrors` and — because
    /// `XML_ERR_RESOURCE_LIMIT`/`XML_ERR_ENTITY_LOOP`/catastrophic levels are
    /// treated specially — sets `disableSAX = 2` so the parser really stops.
    ///
    /// # Safety
    ///
    /// - `ctxt` must be a valid parser context; `str1`/`msg` valid C strings.
    unsafe fn raise_fatal_at_input(
        ctxt: *mut _xmlParserCtxt,
        code: c_int,
        str1: *const c_char,
        msg: *const c_char,
    ) {
        unsafe {
            let mut file_ptr: *const c_char = ptr::null();
            let mut line: c_int = 0;
            let mut col: c_int = 0;
            let mut window: Option<(Vec<u8>, usize)> = None;
            if !(*ctxt).input.is_null() {
                let inp = &*(*ctxt).input;
                file_ptr = inp.filename as *const c_char;
                line = inp.line;
                col = inp.col;
                if !inp.base.is_null()
                    && !inp.end.is_null()
                    && (inp.end as usize) >= (inp.base as usize)
                {
                    let len = inp.end.offset_from(inp.base) as usize;
                    let data = core::slice::from_raw_parts(inp.base, len);
                    let byte_pos = if !inp.cur.is_null() {
                        inp.cur.offset_from(inp.base) as usize
                    } else {
                        0
                    };
                    window = crate::libxml2::xml::parser::tokenizer::window_at_data(data, byte_pos);
                }
            }
            (*ctxt).errNo = code;
            (*ctxt).wellFormed = 0;
            (*ctxt).nbErrors = (*ctxt).nbErrors.wrapping_add(1);
            // UPSTREAM-PARITY (xmlCtxtVErr): RESOURCE_LIMIT is catastrophic —
            // disableSAX = 2 really stops the parser.
            (*ctxt).disableSAX = 2;
            let delivery = crate::libxml2::xml::errors::parser_delivery(ctxt);
            let window_ref = window.as_ref().map(|(w, caret)| (w.as_slice(), *caret));
            crate::libxml2::xml::errors::raise_error_streamed(
                ctxt as *mut c_void,
                crate::libxml2::abi::types::XML_FROM_PARSER,
                code,
                crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_FATAL as c_int,
                file_ptr,
                line,
                col,
                str1,
                ptr::null(),
                ptr::null(),
                0,
                msg,
                window_ref,
                None,
                delivery,
                None,
            );
        }
    }

    /// Upstream `xmlFatalErr(ctxt, XML_ERR_RESOURCE_LIMIT, "Text node too
    /// long, try XML_PARSE_HUGE")`: the message is composed as
    /// `"<errString>: <info>\n"` with `str1 = info`.
    ///
    /// # Safety
    ///
    /// - `ctxt` must be a valid parser context.
    unsafe fn raise_text_too_long(ctxt: *mut _xmlParserCtxt) {
        unsafe {
            let info = c"Text node too long, try XML_PARSE_HUGE";
            let msg = c"Resource limit exceeded: Text node too long, try XML_PARSE_HUGE\n";
            raise_fatal_at_input(ctxt, XML_ERR_RESOURCE_LIMIT, info.as_ptr(), msg.as_ptr());
        }
    }

    /// Upstream `xmlFatalErr(ctxt, XML_ERR_INTERNAL_ERROR, "xmlSAX2Text: no
    /// content")` — the tree/text bookkeeping is inconsistent, which upstream
    /// documents as "Shouldn't happen".
    ///
    /// # Safety
    ///
    /// - `ctxt` must be a valid parser context.
    unsafe fn raise_text_internal_error(ctxt: *mut _xmlParserCtxt, info: &core::ffi::CStr) {
        unsafe {
            let msg = format!("Internal error: {}\n", info.to_string_lossy());
            let msg_c = std::ffi::CString::new(msg).unwrap_or_default();
            raise_fatal_at_input(ctxt, XML_ERR_INTERNAL_ERROR, info.as_ptr(), msg_c.as_ptr());
        }
    }

    /// Append `len` bytes of `ch` to an existing text node, reproducing
    /// upstream `xmlSAX2Text`'s merge branch (`SAX2.c`).
    ///
    /// The parser context carries `nodelen`/`nodemem` — the byte length and
    /// allocation capacity of the current text node's content. Upstream keeps
    /// them precisely so that appending grows the buffer GEOMETRICALLY
    /// (`newSize * 2`) instead of re-measuring with `strlen` and reallocating
    /// to the exact size on every callback. The latter is O(N²) for a text run
    /// delivered in chunks, which is the normal push-parser shape (and the
    /// reason upstream has the bookkeeping at all).
    ///
    /// It also enforces upstream's text-node size limit — `XML_MAX_TEXT_LENGTH`,
    /// lifted to `XML_MAX_HUGE_LENGTH` by `XML_PARSE_HUGE` — as a fatal
    /// `XML_ERR_RESOURCE_LIMIT`.
    ///
    /// Returns `true` when the bytes were appended.
    ///
    /// # Safety
    ///
    /// - `ctxt` must be a valid parser context opened by the parser (its
    ///   `nodelen`/`nodemem` must describe `node->content`); `node` must be a
    ///   live text node; `ch` a valid buffer of at least `len` bytes.
    unsafe fn merge_into_text_node(
        ctxt: *mut _xmlParserCtxt,
        node: *mut _xmlNode,
        ch: *const xmlChar,
        len: c_int,
    ) -> bool {
        if node.is_null() || ch.is_null() || len <= 0 {
            return false;
        }
        unsafe {
            let c = &mut *ctxt;
            let max_size = if (c.options & XML_PARSE_HUGE) != 0 {
                XML_MAX_HUGE_LENGTH
            } else {
                XML_MAX_TEXT_LENGTH
            };
            let old_size = c.nodelen;
            let orig_mem = c.nodemem;
            let mut capacity = orig_mem;
            let mut content = (*node).content;
            // Upstream's "Shouldn't happen": the last child is a text node the
            // parser itself appended to, so its bookkeeping must be live.
            if content.is_null() || capacity <= 0 || old_size < 0 {
                raise_text_internal_error(ctxt, c"xmlSAX2Text: no content");
                return false;
            }
            if len > max_size || old_size > max_size - len {
                raise_text_too_long(ctxt);
                return false;
            }
            let new_size = old_size + len;
            if new_size >= capacity {
                capacity = if new_size <= 20 {
                    40
                } else if new_size > c_int::MAX / 2 {
                    c_int::MAX
                } else {
                    new_size * 2
                };
                // Content that lives inside the node struct (COMPACT) or in
                // the context dictionary must not be realloc'ed in place;
                // move it into a fresh heap buffer (upstream xmlSAX2Text).
                let dict_owned = orig_mem == old_size + 1
                    && !c.dict.is_null()
                    && crate::libxml2::abi::exports_hash::xmlDictOwns(c.dict, content) != 0;
                if content_is_inline(node) || dict_owned {
                    let fresh = allocator::xmlMallocImpl(capacity as usize) as *mut xmlChar;
                    if fresh.is_null() {
                        return false;
                    }
                    ptr::copy_nonoverlapping(content, fresh, old_size as usize);
                    (*node).properties = ptr::null_mut();
                    content = fresh;
                } else {
                    let fresh = allocator::xmlReallocImpl(content as *mut c_void, capacity as usize)
                        as *mut xmlChar;
                    if fresh.is_null() {
                        return false;
                    }
                    content = fresh;
                }
                c.nodemem = capacity;
                (*node).content = content;
            }
            ptr::copy_nonoverlapping(ch, content.add(old_size as usize), len as usize);
            *content.add(new_size as usize) = 0;
            c.nodelen = new_size;
            true
        }
    }

    /// True when the node's `content` points into its own struct (compact
    /// text storage, as produced by the parser under `XML_PARSE_COMPACT`).
    ///
    /// UPSTREAM-PARITY: `debugXML.c` identifies compact text via
    /// `node->content == (xmlChar *) &(node->properties)`; the parser stores
    /// short strings in the memory occupied by the unused `properties` field.
    ///
    /// # Safety
    ///
    /// - `node` must be NULL or a valid, initialized `_xmlNode` that stays
    ///   alive for the call; the `content` and `properties` fields are only
    ///   read and compared as addresses.
    unsafe fn content_is_inline(node: *mut _xmlNode) -> bool {
        if node.is_null() {
            return false;
        }
        unsafe {
            let inline_addr =
                std::ptr::addr_of_mut!((*node).properties) as *mut xmlChar as *const c_void;
            (*node).content as *const c_void == inline_addr
        }
    }

    /// Create a parser text node holding `len` bytes of character data.
    ///
    /// UPSTREAM-PARITY: `xmlSAX2TextNode` (SAX2.c) stores short strings
    /// (`len < 2 * sizeof(void*)`) inside the node struct, overriding the
    /// unused `properties` and `nsDef` fields, when `XML_PARSE_COMPACT` is
    /// set:
    ///
    /// ```c
    /// if ((len < (int) (2 * sizeof(void *))) &&
    ///     (ctxt->options & XML_PARSE_COMPACT)) {
    ///     xmlChar *tmp = (xmlChar *) &(ret->properties);
    ///     memcpy(tmp, str, len);
    ///     tmp[len] = 0;
    ///     intern = tmp;
    /// }
    /// ```
    ///
    /// Returns the new node, or NULL on allocation failure.
    ///
    /// # Safety
    ///
    /// - `ctxt` must be NULL or a valid `_xmlParserCtxt` that stays alive
    ///   for the call; `ch` must be a valid buffer of at least `len` bytes;
    ///   the returned node owns its allocations and must eventually be
    ///   freed through the tree ownership contract; the caller must not
    ///   race this call with mutation of `ctxt`.
    unsafe fn parser_new_text_node(
        ctxt: *mut _xmlParserCtxt,
        ch: *const xmlChar,
        len: c_int,
        force_noncompact: bool,
    ) -> *mut _xmlNode {
        unsafe {
            let compact = !force_noncompact
                && !ctxt.is_null()
                && ((*ctxt).options & XML_PARSE_COMPACT) != 0
                && (len as usize) < 16;
            if compact {
                let node = allocator::xmlMallocZero(size_of::<_xmlNode>()) as *mut _xmlNode;
                if !node.is_null() {
                    (*node).type_ = XML_TEXT_NODE as c_int;
                    (*node).name = allocator::xmlMemStrdupImpl(c"text".as_ptr() as *const c_char)
                        as *mut xmlChar;
                    let inline = std::ptr::addr_of_mut!((*node).properties) as *mut xmlChar;
                    ptr::copy_nonoverlapping(ch, inline, len as usize);
                    *inline.add(len as usize) = 0;
                    (*node).content = inline;
                    // UPSTREAM-PARITY (tree.c): registration hook fires
                    // after the node is fully initialised.
                    crate::libxml2::abi::data_globals::register_node_hook(node);
                }
                node
            } else {
                // Create a null-terminated copy of the character data.
                let content = allocator::xmlMallocImpl((len + 1) as usize) as *mut xmlChar;
                if content.is_null() {
                    return ptr::null_mut();
                }
                ptr::copy_nonoverlapping(ch, content, len as usize);
                *content.add(len as usize) = 0;

                let text = tree::new_text(content as *const xmlChar);
                allocator::xmlFreeImpl(content as *mut c_void);
                text
            }
        }
    }

    /// Build the attribute's value children from a (reference-substituted)
    /// value string, mirroring upstream tree.c `xmlNodeParseAttValue` at the
    /// tree layer. The tokenizer already resolved character references,
    /// predefined entities and (under XML_PARSE_NOENT) declared entities, so
    /// the value can only contain plain text and UNSUBSTITUTED general
    /// entity references `&name;` — those become XML_ENTITY_REF_NODE
    /// children (with the entity attached), text runs become text nodes, and
    /// any other stray `&` (resolved-text from `&amp;`, or a `&#...`-looking
    /// run) stays text. Upstream keeps declared-entity references in
    /// attribute values as entity-ref children and every serializer
    /// re-emits them as `&name;` (gh19612 / the modern serialize_entity_reference
    /// family); with NOENT the refs are already gone and a single text node
    /// results.
    ///
    /// `attr->children`/`last` must already be NULL.
    ///
    /// # Safety
    ///
    /// - `ctxt`/`attr` must be valid; `value` must be readable for `len`
    ///   bytes (NUL-termination not required).
    /// An entity's text as the attribute tokenizer would hand it over
    /// (libxml2 2.9.14 tree.c xmlStringGetNodeList's text): character
    /// references and the five predefined entities decoded, a `&` they give
    /// written `&#38;`, other references left as `&name;`.
    fn predecode_entity_text(t: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(t.len());
        let mut i = 0usize;
        while i < t.len() {
            if t[i] == b'&' {
                if let Some(n) = t[i + 1..].iter().position(|&b| b == b';') {
                    let name = &t[i + 1..i + 1 + n];
                    let ch: Option<u32> = match name {
                        b"amp" => Some(u32::from(b'&')),
                        b"lt" => Some(u32::from(b'<')),
                        b"gt" => Some(u32::from(b'>')),
                        b"quot" => Some(u32::from(b'"')),
                        b"apos" => Some(u32::from(b'\'')),
                        _ => name
                            .strip_prefix(b"#")
                            .and_then(|num| match num.strip_prefix(b"x") {
                                Some(h) => core::str::from_utf8(h)
                                    .ok()
                                    .and_then(|h| u32::from_str_radix(h, 16).ok()),
                                None => core::str::from_utf8(num).ok().and_then(|d| d.parse().ok()),
                            }),
                    };
                    if let Some(c) = ch.and_then(char::from_u32) {
                        if c == '&' {
                            out.extend_from_slice(b"&#38;");
                        } else {
                            out.extend_from_slice(c.encode_utf8(&mut [0u8; 4]).as_bytes());
                        }
                        i += n + 2;
                        continue;
                    }
                }
            }
            out.push(t[i]);
            i += 1;
        }
        out
    }

    unsafe fn parser_build_attr_children(
        ctxt: *mut _xmlParserCtxt,
        attr: *mut _xmlAttr,
        value: *const xmlChar,
        len: c_int,
        had_ref: bool,
    ) {
        if attr.is_null() || value.is_null() || len < 0 {
            return;
        }
        // UPSTREAM-PARITY (libxml2 2.9.14 SAX2.c xmlSAX2AttributeNs): an
        // empty value, written (`x=""`), defaulted by the DTD or normalized
        // to nothing, is one empty text node from xmlSAX2TextNode, with
        // entity substitution or without. 2.15 leaves the attribute
        // childless; PHP sees the child (`$attr->firstChild`).
        if len == 0 {
            let text = unsafe { parser_new_text_node(ctxt, value, 0, false) };
            if !text.is_null() {
                unsafe {
                    (*attr).children = text;
                    (*attr).last = text;
                    (*text).parent = attr as *mut _xmlNode;
                    (*text).doc = (*ctxt).myDoc;
                }
            }
            return;
        }
        let bytes = unsafe { core::slice::from_raw_parts(value, len as usize) };
        // UPSTREAM-PARITY (SAX2.c xmlSAX2AttributeInternal):
        //
        //     if (ctxt->replaceEntities == 0)
        //         xmlNodeParseAttValue(ret->doc, ret, value, SIZE_MAX, NULL);
        //     else if (value != NULL)
        //         ret->children = xmlNewDocText(ctxt->myDoc, value);
        //
        // With entity substitution requested the value is stored VERBATIM as a
        // single text node: a literal `&` in it is data, not the start of a
        // reference. Running the multi-node builder anyway made
        // `v="Mohammed Audi &amp; Ali Golf;Muhammad"` (value after NOENT:
        // `Mohammed Audi & Ali Golf;Muhammad`) treat `& Ali Golf;` as an entity
        // reference, drop the scanned span and leave a NULL-content entity-ref
        // child behind — the C14N of that attribute then lost everything from
        // the `&` on.
        if unsafe { (*ctxt).replaceEntities } != 0 {
            let text = unsafe { parser_new_text_node(ctxt, value, len, false) };
            if !text.is_null() {
                unsafe {
                    (*attr).children = text;
                    (*attr).last = text;
                    (*text).parent = attr as *mut _xmlNode;
                    (*text).doc = (*ctxt).myDoc;
                }
            }
            return;
        }
        let mut head: *mut _xmlNode = ptr::null_mut();
        let mut last: *mut _xmlNode = ptr::null_mut();
        let mut i = 0usize;
        let mut run_start = 0usize;
        let mut any_ref = false;
        let doc = unsafe { (*ctxt).myDoc };

        macro_rules! flush_text_run {
            ($end:expr) => {{
                let run_len = $end - run_start;
                if run_len > 0 {
                    // UPSTREAM-PARITY (tree.c xmlStringDecodeEntities via
                    // xmlSAX2AttributeInternal): the tokenizer represents a
                    // resolved ampersand in an attribute value as the four-byte
                    // token `&#38;` so the SAX layer can tell it from a raw `&`
                    // (SAX2 push consumers observe `&#38;`). The *tree* builder
                    // decodes that token back to a literal `&`, so the
                    // attribute's value is `x&y` for both `x&amp;y` and
                    // `x&#38;y` (serializers then re-emit `&amp;`). Without this
                    // the tree keeps the token and serializes `&amp;#38;`.
                    let run = unsafe { core::slice::from_raw_parts(value.add(run_start), run_len) };
                    let decoded_buf;
                    let (ptr, len) = if run.windows(5).any(|w| w == b"&#38;") {
                        let mut out = Vec::with_capacity(run_len);
                        let mut k = 0usize;
                        while k < run.len() {
                            if run[k..].starts_with(b"&#38;") {
                                out.push(b'&');
                                k += 5;
                            } else {
                                out.push(run[k]);
                                k += 1;
                            }
                        }
                        decoded_buf = out;
                        (decoded_buf.as_ptr(), decoded_buf.len())
                    } else {
                        (run.as_ptr(), run.len())
                    };
                    let text = unsafe {
                        parser_new_text_node(
                            ctxt,
                            ptr,
                            len as c_int,
                            // had-ref values never compact (R-000120); the
                            // multi-node builder only runs for them.
                            true,
                        )
                    };
                    if !text.is_null() {
                        unsafe {
                            (*text).parent = attr as *mut _xmlNode;
                            (*text).doc = doc;
                            if last.is_null() {
                                head = text;
                            } else {
                                (*last).next = text;
                                (*text).prev = last;
                            }
                            last = text;
                        }
                    }
                }
            }};
        }

        while i < bytes.len() {
            if bytes[i] == b'&' {
                // Scan for the terminating ';' of a possible reference.
                let mut j = i + 1;
                while j < bytes.len() && bytes[j] != b';' {
                    j += 1;
                }
                let name_is_ref =
                    j < bytes.len() && j > i + 1 && bytes[i + 1] != b'#' && bytes[i + 1] != b'&';
                if name_is_ref {
                    any_ref = true;
                    flush_text_run!(i);
                    // Create the ENTITY_REF node (upstream xmlNodeParseAttValue
                    // general-entity branch; the node borrows the entity's
                    // content and links the declaration as its only child).
                    let name = &bytes[i + 1..j];
                    let mut name_c = name.to_vec();
                    name_c.push(0);
                    let ent = unsafe {
                        crate::libxml2::xml::entities::get_entity(
                            doc,
                            name_c.as_ptr() as *const xmlChar,
                        )
                    };
                    let is_predef = !ent.is_null()
                        && (*ent).etype
                            == crate::libxml2::abi::types::xmlEntityType::XML_INTERNAL_PREDEFINED_ENTITY
                                as c_int;
                    // Candidate flag convention (parser/state.rs
                    // parse_entity_content): XML_ENT_PARSED = 1 << 0,
                    // XML_ENT_EXPANDING = 1 << 3.
                    const XML_ENT_PARSED: c_int = 1 << 0;
                    const XML_ENT_EXPANDING: c_int = 1 << 3;
                    if !ent.is_null() && !is_predef && (*ent).flags & XML_ENT_EXPANDING != 0 {
                        // Cycle guard: an entity whose replacement is being
                        // materialized right now does not create a reference
                        // node at all (upstream xmlNodeParseAttValue).
                        i = j + 1;
                        run_start = i;
                        continue;
                    }
                    // UPSTREAM-PARITY (tree.c xmlNodeParseAttValue): when an
                    // internal entity is referenced in an attribute value the
                    // declaration's CHILD tree is materialized from its
                    // content once (XML_ENT_PARSED), so the value reader can
                    // expand the reference through the declaration children
                    // (css_selectors/entities, token_list/entities — the tree
                    // keeps `&name;` for round-trip serialization while
                    // getAttribute reads the expanded value).
                    if !ent.is_null()
                        && !is_predef
                        && (*ent).flags & XML_ENT_PARSED == 0
                        && !(*ent).content.is_null()
                    {
                        (*ent).flags |= XML_ENT_EXPANDING;
                        let c = (*ent).content;
                        // libxml2 2.9.14 tree.c xmlStringGetNodeList: in the
                        // entity's text, character references and the
                        // predefined entities are text. This builder reads
                        // values as the tokenizer leaves them (those already
                        // decoded, `&` as `&#38;`), so decode them first.
                        let text = predecode_entity_text(unsafe {
                            core::ffi::CStr::from_ptr(c as *const c_char).to_bytes()
                        });
                        let clen = c_int::try_from(text.len()).unwrap_or(c_int::MAX);
                        if clen > 0 {
                            let ent_attr = ent as *mut _xmlAttr;
                            // Parse the entity content into the declaration's
                            // children (self-recursion; the EXPANDING flag
                            // prevents cycles).
                            parser_build_attr_children(ctxt, ent_attr, text.as_ptr(), clen, true);
                        }
                        (*ent).flags &= !XML_ENT_EXPANDING;
                        (*ent).flags |= XML_ENT_PARSED;
                    }
                    let node = unsafe {
                        crate::libxml2::abi::allocator::xmlMallocZero(
                            core::mem::size_of::<_xmlNode>(),
                        ) as *mut _xmlNode
                    };
                    if !node.is_null() {
                        unsafe {
                            (*node).type_ = XML_ENTITY_REF_NODE as c_int;
                            (*node).name = crate::libxml2::xml::string::xml_strndup(
                                name_c.as_ptr() as *const xmlChar,
                                name.len(),
                            );
                            (*node).doc = doc;
                            (*node).parent = attr as *mut _xmlNode;
                            if !ent.is_null() {
                                (*node).content = (*ent).content;
                                (*node).children = ent as *mut _xmlNode;
                                (*node).last = ent as *mut _xmlNode;
                            }
                            if last.is_null() {
                                head = node;
                            } else {
                                (*last).next = node;
                                (*node).prev = last;
                            }
                            last = node;
                            crate::libxml2::abi::data_globals::register_node_hook(node);
                        }
                    }
                    i = j + 1;
                    run_start = i;
                    continue;
                }
            }
            i += 1;
        }
        flush_text_run!(bytes.len());

        if any_ref && !head.is_null() {
            unsafe {
                (*attr).children = head;
                (*attr).last = last;
            }
        } else if head.is_null() {
            // No general reference survived substitution (e.g. `&amp;` only)
            // AND no text run was flushed — build a single text node,
            // non-compact because the raw value had a reference (upstream's
            // dup'd-value text node, R-000120).
            let text = unsafe { parser_new_text_node(ctxt, value, len, had_ref) };
            if !text.is_null() {
                unsafe {
                    (*text).parent = attr as *mut _xmlNode;
                    (*text).doc = doc;
                    (*attr).children = text;
                    (*attr).last = text;
                }
            }
        } else {
            // any_ref == false: the final flush_text_run! above already built
            // exactly one full-length text node into head/last (no reference
            // boundaries were crossed). Reusing it avoids leaking that node
            // (Phase 16 ASan fuzz finding: one _xmlNode per entity-bearing
            // attribute value whose substitution contained no general
            // reference, e.g. `x="&amp;"`).
            unsafe {
                (*attr).children = head;
                (*attr).last = last;
            }
        }
    }
    /// Set an attribute on `node` with `len` bytes of value, mirroring
    /// `tree::set_prop` but building the value text node with
    /// `parser_new_text_node` so short attribute values are compact under
    /// `XML_PARSE_COMPACT` (upstream `xmlSAX2AttributeNs` behavior).
    ///
    /// `had_ref` mirrors upstream's dup-detection: when the raw attribute
    /// value contained an entity/character reference, the parser passes a
    /// non-NULL valueEnd (the value was duplicated and null-terminated) and
    /// `xmlSAX2AttributeNs` builds the value through `xmlNodeParseAttValue`,
    /// which never produces compact text. The candidate's tokenizer decodes
    /// references before this layer, so the signal is carried explicitly and
    /// forces the non-compact path (R-000120); surviving general references
    /// become entity-ref children (`parser_build_attr_children`).
    ///
    /// Returns the attribute, or NULL on failure.
    ///
    /// # Safety
    ///
    /// - `ctxt` must be a valid `_xmlParserCtxt`; `node` must be a valid
    ///   `_xmlNode`; `name`, `prefix` and `value` must be NULL or valid
    ///   NUL-terminated strings, and `value` must be readable for
    ///   `value_len` bytes; the node, its namespace chain and the parser
    ///   context must stay alive for the call; created attributes are
    ///   owned by the node's property list.
    unsafe fn parser_set_prop(
        ctxt: *mut _xmlParserCtxt,
        node: *mut _xmlNode,
        name: *const xmlChar,
        prefix: *const xmlChar,
        value: *const xmlChar,
        value_len: isize,
        had_ref: bool,
    ) -> *mut _xmlAttr {
        // A negative length is invalid; an EMPTY value (len 0) is a real
        // attribute (`bar=""`) and must be created (upstream
        // xmlSAX2AttributeNs) — xmlGetProp reports childless attributes as
        // "".
        if node.is_null() || name.is_null() || value.is_null() || value_len < 0 {
            return ptr::null_mut();
        }
        unsafe {
            let n = &mut *node;

            // UPSTREAM-PARITY (xmlSAX2AttributeNs): the attribute namespace is
            // resolved by prefix against the parser's namespace scope — the
            // element's own declarations plus its ancestors. The new element is
            // not yet linked to its parent (add_child runs after attributes),
            // so the own-decl chain is scanned directly and the ancestor scope
            // via ctxt->node (the parent before the element push).
            let ns = if prefix.is_null() {
                ptr::null_mut()
            } else {
                let mut found = ptr::null_mut();
                let mut own = (*node).nsDef;
                while !own.is_null() {
                    let d = &*own;
                    if !d.prefix.is_null()
                        && crate::libxml2::abi::exports_xml2::xmlStrEqual(d.prefix, prefix) != 0
                    {
                        found = own;
                        break;
                    }
                    own = (*own).next;
                }
                if found.is_null() {
                    // UPSTREAM-PARITY (SAX2.c xmlSAX2AttributeNs): the
                    // ancestor scope is the parser context's current node;
                    // for the root element that is the document itself, so a
                    // NULL ctxt->node falls back to the document (which
                    // carries the materialized xml namespace and any
                    // document-level declarations). Without this, xml:lang
                    // on the root element would lose its binding (R-000166).
                    let scope = if (*ctxt).node.is_null() {
                        (*ctxt).myDoc as *mut _xmlNode
                    } else {
                        (*ctxt).node
                    };
                    if !scope.is_null() {
                        found = tree::search_ns(n.doc, scope, prefix);
                    }
                }
                found
            };

            // Update an existing attribute with the same name and namespace.
            let mut existing = n.properties;
            while !existing.is_null() {
                let attr = &*existing;
                let same_name = !attr.name.is_null()
                    && crate::libxml2::abi::exports_xml2::xmlStrEqual(attr.name, name) != 0;
                let same_ns = match (attr.ns, ns) {
                    (a, b) if a == b => true,
                    (a, b) if a.is_null() || b.is_null() => false,
                    (a, b) => {
                        let (ah, bh) = ((*a).href, (*b).href);
                        !ah.is_null()
                            && !bh.is_null()
                            && crate::libxml2::abi::exports_xml2::xmlStrEqual(ah, bh) != 0
                    }
                };
                if same_name && same_ns {
                    if !attr.children.is_null() {
                        tree::free_node_list(attr.children);
                        let attr_mut = existing;
                        (*attr_mut).children = ptr::null_mut();
                        (*attr_mut).last = ptr::null_mut();
                    }
                    // Reference-bearing values build entity-ref children
                    // (upstream xmlNodeParseAttValue).
                    if had_ref {
                        let attr_mut = existing;
                        parser_build_attr_children(ctxt, attr_mut, value, value_len as c_int, true);
                    } else {
                        let text = parser_new_text_node(ctxt, value, value_len as c_int, false);
                        if !text.is_null() {
                            let attr_mut = existing;
                            (*attr_mut).children = text;
                            (*attr_mut).last = text;
                            (*text).parent = existing as *mut _xmlNode;
                            (*text).doc = (*ctxt).myDoc;
                        }
                    }
                    return existing;
                }
                existing = (*existing).next;
            }

            // Create a new attribute.
            let attr = allocator::xmlMallocZero(size_of::<_xmlAttr>() as usize) as *mut _xmlAttr;
            if attr.is_null() {
                return ptr::null_mut();
            }
            (*attr).type_ = XML_ATTRIBUTE_NODE as c_int;
            // UPSTREAM-PARITY (SAX2.c xmlSAX2AttributeNs): with dictNames
            // the attribute name is the dict-interned string (borrowed,
            // never freed by xmlFreeProp — DICT_FREE); otherwise it is
            // duplicated.
            (*attr).name = if (*ctxt).dictNames != 0 && !(*ctxt).dict.is_null() {
                crate::libxml2::abi::exports_xml2::xmlDictLookup((*ctxt).dict, name, -1)
            } else {
                crate::libxml2::xml::string::xml_strdup(name) as *const xmlChar
            };
            (*attr).ns = ns;
            (*attr).parent = node;
            // UPSTREAM-PARITY (SAX2.c xmlSAX2AttributeNs): the attribute
            // belongs to the parser's document (the element's own doc pointer
            // is only propagated when the node is linked into the tree).
            (*attr).doc = (*ctxt).myDoc;
            // UPSTREAM-PARITY (tree.c xmlNewProp): atype is left at the
            // zero-initialised value (0) for instance attributes; the
            // XML_ATTRIBUTE_* values are used by DTD attribute declarations.

            // Reference-bearing values build entity-ref children (upstream
            // xmlSAX2AttributeNs -> xmlNodeParseAttValue, gh19612); a plain
            // value is a single (possibly compact) text node.
            if had_ref {
                parser_build_attr_children(ctxt, attr, value, value_len as c_int, true);
            } else {
                let text = parser_new_text_node(ctxt, value, value_len as c_int, false);
                if !text.is_null() {
                    (*attr).children = text;
                    (*attr).last = text;
                    (*text).parent = attr as *mut _xmlNode;
                    (*text).doc = (*ctxt).myDoc;
                }
            }

            // Add to the node's property list.
            if n.properties.is_null() {
                n.properties = attr;
            } else {
                let mut last = n.properties;
                while !(*last).next.is_null() {
                    last = (*last).next;
                }
                (*last).next = attr;
                (*attr).prev = last;
            }
            attr
        }
    }

    // ═══════════════════════════════════════════════════════════════════════
    // Document lifecycle
    // ═══════════════════════════════════════════════════════════════════════

    /// Default `startDocument` handler.
    ///
    /// Creates a new document and stores it in the parser context.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    pub unsafe extern "C" fn startDocument(ctx: *mut c_void) {
        // SAFETY: Caller guarantees `ctx` is a valid parser context.
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() {
            return;
        }

        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &mut *ctxt;

            // Create a new document with default version "1.0".
            let doc = tree::new_doc(ptr::null());
            if doc.is_null() {
                return;
            }

            c.myDoc = doc;
            c.wellFormed = 1;

            // UPSTREAM-PARITY (SAX2.c xmlSAX2StartDocument): the document
            // records the current input's filename as its URL, so consumers
            // (debug dumps, error messages, XSLT runtime diagnostics) see the
            // source name.
            if !c.input.is_null() && !(*c.input).filename.is_null() {
                (*doc).URL = crate::libxml2::xml::string::xml_strdup(
                    (*c.input).filename as *const crate::libxml2::abi::types::xmlChar,
                );
            }

            // UPSTREAM-PARITY (SAX2.c xmlSAX2StartDocument): the parser
            // owns the document properties; the flags are set at
            // endDocument. parseFlags mirrors the parse options, and the
            // document shares the parser's dictionary (refcounted).
            (*doc).properties = 0;
            (*doc).parseFlags = c.options;
            (*doc).standalone = c.standalone;
            if c.dictNames != 0 {
                if c.dict.is_null() {
                    c.dict = crate::libxml2::abi::exports_xml2::xmlDictCreate();
                }
                if !c.dict.is_null() {
                    (*doc).dict = c.dict;
                    crate::libxml2::abi::exports_hash::xmlDictReference(c.dict);
                }
            }
        }
    }

    /// Default `endDocument` handler.
    ///
    /// Finalizes the document (marks it well-formed if applicable).
    /// Propagates version/encoding from the parser context to the document.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    pub unsafe extern "C" fn endDocument(ctx: *mut c_void) {
        // SAFETY: Caller guarantees `ctx` is a valid parser context.
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() {
            return;
        }

        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            // UPSTREAM-PARITY (SAX2.c xmlSAX2EndDocument, libxml2 2.9.14): a
            // validating parse ends with the document-wide checks (IDREFs).
            if validating(&*ctxt) {
                let vctxt = ptr::addr_of_mut!((*ctxt).vctxt);
                let ok =
                    crate::libxml2::xml::validation::validate_document_final(vctxt, (*ctxt).myDoc);
                (*ctxt).valid &= ok;
            }
            let c = &*ctxt;
            if !c.myDoc.is_null() {
                // Propagate version from context to document.
                if !c.version.is_null() && (*c.myDoc).version.is_null() {
                    let dup = allocator::xmlMemStrdupImpl(c.version as *const c_char);
                    (*c.myDoc).version = dup as *mut xmlChar;
                }

                // Propagate encoding from context to document. UPSTREAM-PARITY
                // (SAX2.c xmlSAX2EndDocument): the document encoding is the
                // ACTUAL encoding (xmlGetActualEncoding — the input encoder's
                // name when the caller installed one), never a declaration the
                // caller asked to ignore. Under XML_PARSE_IGNORE_ENC the
                // context copy would shadow the override (PHP Dom\XMLDocument
                // overrideEncoding fills doc->encoding itself when NULL).
                if c.encoding.is_null()
                    || c.options & crate::libxml2::abi::types::XML_PARSE_IGNORE_ENC == 0
                {
                    if !c.encoding.is_null() && (*c.myDoc).encoding.is_null() {
                        let dup = allocator::xmlMemStrdupImpl(c.encoding as *const c_char);
                        (*c.myDoc).encoding = dup as *mut xmlChar;
                    }
                }

                // Mark the document as well-formed if no errors occurred
                // (upstream xmlSAX2EndDocument flag set).
                if c.wellFormed != 0 {
                    (*(c.myDoc)).properties |= XML_DOC_WELLFORMED as c_int;
                    if c.valid != 0 {
                        (*(c.myDoc)).properties |= XML_DOC_DTDVALID as c_int;
                    }
                    if c.nsWellFormed != 0 {
                        (*(c.myDoc)).properties |= XML_DOC_NSVALID as c_int;
                    }
                }
            }
        }
    }

    // ═══════════════════════════════════════════════════════════════════════
    // Element stack operations (SAX2)
    // ═══════════════════════════════════════════════════════════════════════

    /// Default `startElementNs` handler.
    ///
    /// Creates a new element node, sets up namespaces, processes attributes,
    /// and pushes the node onto the element stack.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `localname` must be a valid null-terminated string.
    /// - `prefix` and `URI` may be NULL.
    /// - `namespaces` points to an array of `2 * nb_namespaces` pointers, or NULL.
    /// - `attributes` points to an array of `5 * nb_attributes` pointers, or NULL.
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn startElementNs(
        ctx: *mut c_void,
        localname: *const xmlChar,
        prefix: *const xmlChar,
        URI: *const xmlChar,
        nb_namespaces: c_int,
        namespaces: *mut *const xmlChar,
        nb_attributes: c_int,
        nb_defaulted: c_int,
        attributes: *mut *const xmlChar,
    ) {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || localname.is_null() {
            return;
        }

        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &mut *ctxt;

            // UPSTREAM-PARITY (SAX2.c xmlSAX2StartElementNs): DTD defaulted
            // attributes are only materialised as real attribute nodes when
            // XML_COMPLETE_ATTRS is requested (XML_PARSE_DTDATTR / the
            // xmlLoadExtDtdDefaultValue global); otherwise they are subtracted
            // from the attribute count so the tree keeps only the tag's own
            // attributes (DOM loadXML with an ATTLIST default must NOT create
            // the default as a real attribute — php removeAttribute/toggle
            // rely on xmlHasProp reporting the DTD declaration instead).
            let mut effective_nb_attributes = nb_attributes;
            if nb_defaulted != 0
                && (c.options & crate::libxml2::abi::types::XML_PARSE_DTDATTR == 0)
                && (c.loadsubset & crate::libxml2::abi::constants::XML_COMPLETE_ATTRS == 0)
            {
                effective_nb_attributes -= nb_defaulted;
            }

            // Determine the parent node for this element.
            let parent = if c.nodeNr > 0 && !c.nodeTab.is_null() {
                let idx = (c.nodeNr - 1) as usize;
                *c.nodeTab.add(idx)
            } else {
                // No parent — this is the root element. Add it to the document.
                ptr::null_mut()
            };

            // Create the element node.
            // UPSTREAM-PARITY (SAX2.c xmlSAX2StartElementNs): when the
            // element's prefix is not bound to any namespace (URI == NULL),
            // the raw QName is kept as the node name and the namespace stays
            // NULL (the 'rare case of an undefined namespace prefix'
            // handling with xmlBuildQName). This keeps `<p:b/>` serializing
            // as `<p:b/>` instead of dropping the prefix.
            let name_owned: Vec<u8>;
            let (node_name, ns) = if URI.is_null() && !prefix.is_null() {
                let mut q = Vec::new();
                q.extend_from_slice({
                    core::slice::from_raw_parts(
                        prefix,
                        crate::libxml2::xml::tree::xml_strlen(prefix) as usize,
                    )
                });
                q.push(b':');
                q.extend_from_slice({
                    core::slice::from_raw_parts(
                        localname,
                        crate::libxml2::xml::tree::xml_strlen(localname) as usize,
                    )
                });
                q.push(0);
                name_owned = q;
                (name_owned.as_ptr() as *const xmlChar, ptr::null_mut())
            } else if URI.is_null() && prefix.is_null() {
                (localname, ptr::null_mut())
            } else {
                // Search for an existing namespace declaration on the parent
                // chain that matches this prefix/URI combination.
                (localname, tree::search_ns(c.myDoc, parent, prefix))
            };

            let node = if c.dictNames != 0 && !c.dict.is_null() {
                // UPSTREAM-PARITY (parser.c xmlParseStartTag2 + SAX2.c
                // xmlSAX2StartElementNs): with dictNames the parser interns
                // the element name in the context dictionary and the node
                // BORROWS the interned string (xmlNewDocNodeEatName).
                // Consumers (lxml objectify `_tagMatches`, `xmlDictExists`
                // probes) rely on node names being pointer-identical to
                // dict lookup results.
                let interned =
                    crate::libxml2::abi::exports_xml2::xmlDictLookup(c.dict, node_name, -1);
                if interned.is_null() {
                    tree::new_node(ns, node_name)
                } else {
                    tree::new_node_eat_name(ns, interned)
                }
            } else {
                tree::new_node(ns, node_name)
            };
            if node.is_null() {
                return;
            }

            // UPSTREAM-PARITY (SAX2.c xmlSAX2StartElementNs builds the node
            // with xmlNewDocNodeEatName(ctxt->myDoc, ...)): the element is
            // created as a child of the parser's document. Without this the
            // node's doc stays NULL until it is linked into a tree, which
            // never happens for unlinked fragments (xmlParseInNodeContext
            // unlinks the parsed list — nokogiri's `noko_xml_document_pin_node`
            // then dereferences a NULL node->doc).
            (*node).doc = c.myDoc;

            // UPSTREAM-PARITY: nodes carry the line of their construct.
            (*node).line = current_line(ctxt);

            // UPSTREAM-PARITY (SAX2.c xmlSAX2StartElementNs): namespace
            // declarations are built from the namespaces array only; the
            // node's namespace is resolved against its own declarations
            // first, then the parent chain (already searched above). This
            // avoids double-registering the default namespace declaration.
            let mut own_ns: *mut _xmlNs = ptr::null_mut();
            if nb_namespaces > 0 && !namespaces.is_null() {
                let mut i: c_int = 0;
                while i < nb_namespaces {
                    let ns_prefix = *namespaces.add((i * 2) as usize);
                    let ns_uri = *namespaces.add((i * 2 + 1) as usize);
                    let new_ns = tree::new_ns(node, ns_uri, ns_prefix);
                    // UPSTREAM-PARITY (SAX2.c xmlSAX2StartElementNs): a
                    // validating parse checks each declaration.
                    if !new_ns.is_null() && validating(c) {
                        let vctxt = ptr::addr_of_mut!((*ctxt).vctxt);
                        let ok = crate::libxml2::xml::validation::validate_one_namespace(
                            vctxt, c.myDoc, node, prefix, new_ns, ns_uri,
                        );
                        c.valid &= ok;
                    }
                    if own_ns.is_null() && !URI.is_null() && !new_ns.is_null() {
                        let same = if ns_prefix.is_null() {
                            prefix.is_null()
                        } else if prefix.is_null() {
                            false
                        } else {
                            crate::libxml2::abi::exports_xml2::xmlStrEqual(ns_prefix, prefix) != 0
                        };
                        if same {
                            own_ns = new_ns;
                        }
                    }
                    i += 1;
                }
            }
            if !own_ns.is_null() {
                (*node).ns = own_ns;
            }
            // UPSTREAM-PARITY (libxml2 2.9.14 SAX2.c xmlSAX2StartElementNs):
            // a namespace the parser resolved that the tree above the node
            // does not declare (an element in entity content whose prefix
            // is bound outside the entity) gets a declaration with a NULL
            // href on the node, which stays in no namespace, and a warning.
            if !URI.is_null() && (*node).ns.is_null() {
                if !prefix.is_null() && is_xml_prefix(prefix) {
                    (*node).ns = tree::search_ns(c.myDoc, node, prefix);
                }
                if (*node).ns.is_null() && !tree::new_ns(node, ptr::null(), prefix).is_null() {
                    if prefix.is_null() {
                        raise_ns_warning(ctxt, c"Namespace default prefix was not found\n", prefix);
                    } else {
                        let msg = format!(
                            "Namespace prefix {} was not found\n",
                            core::ffi::CStr::from_ptr(prefix.cast()).to_string_lossy()
                        );
                        let msg = std::ffi::CString::new(msg).unwrap_or_default();
                        raise_ns_warning(ctxt, &msg, prefix);
                    }
                }
            }

            // UPSTREAM-PARITY (parser.c 2.9.14 nodePush, called here before
            // the node is linked and its attributes built): with more than
            // xmlParserMaxDepth nodes on the stack and no XML_PARSE_HUGE,
            // "Excessive depth in document" (XML_ERR_INTERNAL_ERROR, int1 the
            // limit) is raised at the parser's position, the tag's closing
            // `>`, the parser halts, and the node is freed unlinked.
            if c_uint::try_from(c.nodeNr).unwrap_or(0)
                > crate::libxml2::xml::parser::state::parser_max_depth()
                && (c.options & crate::libxml2::abi::types::XML_PARSE_HUGE) == 0
            {
                tree::free_node(node);
                raise_excessive_depth(ctxt);
                return;
            }

            // Process attributes.
            if effective_nb_attributes > 0 && !attributes.is_null() {
                let mut i: c_int = 0;
                while i < effective_nb_attributes {
                    let attr_idx = (i * 5) as usize;
                    let attr_name = *attributes.add(attr_idx); // localname
                    let attr_prefix = *attributes.add(attr_idx + 1); // prefix (or NULL)
                    let attr_uri = *attributes.add(attr_idx + 2); // URI (or NULL)
                    let attr_value_start = *attributes.add(attr_idx + 3); // start of value
                    let attr_value_end = *attributes.add(attr_idx + 4); // past end of value

                    if !attr_name.is_null() && !attr_value_start.is_null() {
                        // Compute attribute value length.
                        // If value_end is NULL, the value is null-terminated;
                        // otherwise, value_end points past the last character.
                        // UPSTREAM-PARITY (SAX2.c xmlSAX2AttributeNs): a
                        // non-NULL value_end means the parser duplicated the
                        // value because it contained an entity/character
                        // reference (the raw string is null-terminated there)
                        // — the value node is then built through
                        // xmlNodeParseAttValue and is never compact
                        // (R-000120).
                        let had_ref = !attr_value_end.is_null();
                        let value_len = if attr_value_end.is_null() {
                            // Compute length from null-terminated string
                            let mut len: isize = 0;
                            {
                                while *attr_value_start.offset(len) != 0 {
                                    len += 1;
                                }
                            }
                            len
                        } else {
                            attr_value_end.offset_from(attr_value_start)
                        };
                        // UPSTREAM-PARITY: xmlSAX2AttributeNs builds the
                        // attribute value text with xmlSAX2TextNode, so
                        // short values are compact under XML_PARSE_COMPACT.
                        //
                        // UPSTREAM-PARITY (SAX2.c xmlSAX2StartElementNs):
                        // an attribute whose prefix is not bound (URI ==
                        // NULL) keeps the raw QName as its name with a
                        // NULL namespace (xmlBuildQName), so `<a p:x="1"/>`
                        // serializes as `p:x` rather than losing the
                        // prefix.
                        let qname_owned: Vec<u8>;
                        let (attr_name_eff, attr_prefix_eff) =
                            if !attr_prefix.is_null() && attr_uri.is_null() {
                                let mut q: Vec<u8> = Vec::new();
                                q.extend_from_slice({
                                    core::slice::from_raw_parts(
                                        attr_prefix,
                                        crate::libxml2::xml::tree::xml_strlen(attr_prefix) as usize,
                                    )
                                });
                                q.push(b':');
                                q.extend_from_slice({
                                    core::slice::from_raw_parts(
                                        attr_name,
                                        crate::libxml2::xml::tree::xml_strlen(attr_name) as usize,
                                    )
                                });
                                q.push(0);
                                qname_owned = q;
                                (qname_owned.as_ptr() as *const xmlChar, ptr::null())
                            } else {
                                (attr_name, attr_prefix)
                            };
                        // UPSTREAM-PARITY (SAX2.c xmlSAX2AttributeNs): the
                        // attribute is created even for an EMPTY value
                        // (`bar=""` — value_len 0 yields an attribute with
                        // no text child, which xmlGetProp reports as "").
                        let attr = parser_set_prop(
                            ctxt,
                            node,
                            attr_name_eff,
                            attr_prefix_eff,
                            attr_value_start,
                            value_len,
                            had_ref,
                        );
                        // UPSTREAM-PARITY (SAX2.c xmlSAX2AttributeNs tail):
                        // ID/IDREF attributes are registered against the
                        // DTD attribute declarations, by the validation when
                        // the parse validates.
                        let validate_attr = !attr.is_null() && validating(c);
                        if validate_attr {
                            validate_attribute(ctxt, node, attr, attr_value_start, value_len);
                        }
                        if !attr.is_null() && !validate_attr {
                            let av = (*attr).children;
                            let v = if av.is_null() || (*av).content.is_null() {
                                ptr::null()
                            } else {
                                (*av).content
                            };
                            if !v.is_null() {
                                // UPSTREAM-PARITY (SAX2.c xmlSAX2AttributeNs):
                                // ID/IDREF registration is skipped when the
                                // caller requested XML_SKIP_IDS. lxml's
                                // _initSaxDocument sets it (via loadsubset) for
                                // XMLParser(collect_ids=False), so
                                // getelementids() / XMLDTDID return an empty
                                // dict.
                                let skip_ids = (c.loadsubset
                                    & crate::libxml2::abi::constants::XML_SKIP_IDS)
                                    != 0;
                                if !skip_ids {
                                    let res =
                                        crate::libxml2::xml::validation::is_id(c.myDoc, node, attr);
                                    if res > 0 {
                                        let reg = crate::libxml2::xml::validation::add_id(
                                            ptr::null_mut(),
                                            c.myDoc,
                                            v,
                                            attr,
                                        );
                                        // UPSTREAM-PARITY (SAX2.c
                                        // xmlSAX2AttributeNs tail): a duplicate
                                        // ID value is reported through the
                                        // parser's validation context —
                                        // "ID %s already defined" at the
                                        // attribute's position (php surfaces it as
                                        // a warning; Dom\XMLDocument
                                        // createFromString bug79701 expects it).
                                        if reg.is_null() {
                                            let msg = format!(
                                                "ID {} already defined\n\0",
                                                crate::libxml2::xml::string::xmlstr_to_string(v)
                                            );
                                            default_sax_handler::raise_ctxt_validity_error(
                                                ctxt,
                                                513, // XML_DTD_ID_REDEFINED
                                                msg.as_ptr() as *const c_char,
                                            );
                                        }
                                    } else if crate::libxml2::xml::validation::is_ref(
                                        c.myDoc, node, attr,
                                    ) > 0
                                    {
                                        crate::libxml2::xml::validation::add_ref(
                                            ptr::null_mut(),
                                            c.myDoc,
                                            v,
                                            attr,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    i += 1;
                }
            }

            // Add the node to the tree.
            if !parent.is_null() {
                tree::add_child(parent, node);
            } else {
                // This is the root element — attach it to the document.
                if !c.myDoc.is_null() {
                    tree::add_child(c.myDoc as *mut _xmlNode, node);
                }
            }

            // Push the node onto the element stack.
            c.node = node;
            // Extend nodeTab if needed.
            if c.nodeNr >= c.nodeMax {
                let new_max = if c.nodeMax == 0 { 8 } else { c.nodeMax * 2 };
                let new_size = (new_max as usize) * size_of::<*mut _xmlNode>();
                let new_tab = allocator::xmlReallocImpl(c.nodeTab as *mut c_void, new_size)
                    as *mut *mut _xmlNode;
                if !new_tab.is_null() {
                    c.nodeTab = new_tab;
                    c.nodeMax = new_max;
                }
            }
            if c.nodeNr < c.nodeMax && !c.nodeTab.is_null() {
                *c.nodeTab.add(c.nodeNr as usize) = node;
                c.nodeNr += 1;
            }
            validate_root_once(ctxt);
        }
    }

    /// Default `endElementNs` handler.
    ///
    /// Pops the current element from the element stack.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    pub unsafe extern "C" fn endElementNs(
        ctx: *mut c_void,
        _localname: *const xmlChar,
        _prefix: *const xmlChar,
        _URI: *const xmlChar,
    ) {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() {
            return;
        }

        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &mut *ctxt;

            // Pop the element stack.
            if c.nodeNr > 0 {
                c.nodeNr -= 1;
            }

            // Update the current node pointer to the new top of stack.
            if c.nodeNr > 0 && !c.nodeTab.is_null() {
                let idx = (c.nodeNr - 1) as usize;
                c.node = *c.nodeTab.add(idx);
            } else {
                c.node = ptr::null_mut();
            }
        }
    }

    // ═══════════════════════════════════════════════════════════════════════
    // Content handlers
    // ═══════════════════════════════════════════════════════════════════════

    /// Upstream `xmlSAX2Text`'s tail: a text node records the current input
    /// line, clamped to `USHRT_MAX`; beyond that (`XML_PARSE_BIG_LINES`) the
    /// real line is stored in `psvi` as `XML_INT_TO_PTR(line)` and read back by
    /// `xmlGetLineNo` (`tree.c`). No other node type records the big line, so
    /// callers pass the type they are handling.
    ///
    /// # Safety
    ///
    /// - `ctxt` must be a valid parser context; `node` a live node of `type_`.
    /// The error half of libxml2 2.9.14 `nodePush`'s depth limit:
    /// `xmlFatalErrMsgInt(ctxt, XML_ERR_INTERNAL_ERROR, "Excessive depth in
    /// document: %d use XML_PARSE_HUGE option\n", xmlParserMaxDepth)`, then
    /// `xmlHaltParser` (disableSAX = 2 is this parser's stop). The error is
    /// streamed with the current input's file, line, column and window.
    ///
    /// # Safety
    ///
    /// `ctxt` must be a valid parser context whose `input` is NULL or a valid
    /// input over the live parser buffer.
    unsafe fn raise_excessive_depth(ctxt: *mut _xmlParserCtxt) {
        unsafe {
            let c = &mut *ctxt;
            let max_depth = crate::libxml2::xml::parser::state::parser_max_depth().cast_signed();
            let msg_c =
                std::ffi::CString::new(crate::libxml2::xml::parser::state::excessive_depth_msg())
                    .unwrap_or_default();
            let mut file_ptr = ptr::null();
            let mut line = 0i32;
            let mut col = 0i32;
            let mut window: Option<(Vec<u8>, usize)> = None;
            if !c.input.is_null() {
                let inp = &*c.input;
                file_ptr = inp.filename;
                line = inp.line;
                col = inp.col;
                if !inp.base.is_null()
                    && !inp.end.is_null()
                    && (inp.end as usize) >= (inp.base as usize)
                {
                    // SAFETY: the input's base/end point into the live
                    // parser InputBuffer (alive for the whole parse).
                    let len = inp.end.offset_from(inp.base) as usize;
                    let data = core::slice::from_raw_parts(inp.base, len);
                    let byte_pos = if inp.cur.is_null() {
                        0
                    } else {
                        inp.cur.offset_from(inp.base) as usize
                    };
                    window = crate::libxml2::xml::parser::tokenizer::window_at_data(data, byte_pos);
                }
            }
            c.errNo = crate::libxml2::abi::types::XML_ERR_INTERNAL_ERROR;
            c.wellFormed = 0;
            c.nbErrors = c.nbErrors.wrapping_add(1);
            c.disableSAX = 2;
            let delivery = crate::libxml2::xml::errors::parser_delivery(ctxt);
            let window_ref = window.as_ref().map(|(w, caret)| (w.as_slice(), *caret));
            crate::libxml2::xml::errors::raise_error_streamed(
                ctxt.cast::<c_void>(),
                crate::libxml2::abi::types::XML_FROM_PARSER,
                crate::libxml2::abi::types::XML_ERR_INTERNAL_ERROR,
                crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_FATAL as c_int,
                file_ptr,
                line,
                col,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                max_depth,
                msg_c.as_ptr(),
                window_ref,
                None,
                delivery,
                None,
            );
        }
    }

    unsafe fn set_text_node_line(ctxt: *mut _xmlParserCtxt, node: *mut _xmlNode, type_: c_int) {
        if node.is_null() || ctxt.is_null() || (*ctxt).input.is_null() || (*ctxt).linenumbers == 0 {
            return;
        }
        if type_ != XML_TEXT_NODE as c_int {
            return;
        }
        let l = (*(*ctxt).input).line;
        if (l as u32) < u32::from(u16::MAX) {
            (*node).line = l as u16;
        } else {
            (*node).line = u16::MAX;
            if ((*ctxt).options & XML_PARSE_BIG_LINES) != 0 {
                (*node).psvi = l as usize as *mut c_void;
            }
        }
    }

    /// Default `characters` handler.
    ///
    /// UPSTREAM-PARITY (`SAX2.c` `xmlSAX2Characters` -> `xmlSAX2Text`): the
    /// bytes are merged into the parent's LAST child when it is a text node,
    /// and otherwise become a new text node. The merge grows the content with
    /// the `ctxt->nodelen`/`nodemem` bookkeeping (amortised O(1)) instead of
    /// re-measuring with `strlen` and reallocating to the exact size on every
    /// callback — which is O(N²) for a text run delivered in chunks.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `ch` must be a valid pointer to a buffer of at least `len` bytes.
    pub unsafe extern "C" fn characters(ctx: *mut c_void, ch: *const xmlChar, len: c_int) {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || ch.is_null() || len <= 0 {
            return;
        }

        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            // Determine the parent node (current element or document).
            let parent = {
                let c = &*ctxt;
                if c.nodeNr > 0 && !c.nodeTab.is_null() {
                    let idx = (c.nodeNr - 1) as usize;
                    *c.nodeTab.add(idx)
                } else {
                    c.myDoc as *mut _xmlNode
                }
            };

            if parent.is_null() {
                return;
            }

            // UPSTREAM-PARITY (SAX2.c xmlSAX2Text): merge character data into
            // the parent's LAST child when it is a text node. §16.5: the last
            // child is parent->last — O(1) — never a sibling walk (a root with
            // N element children + inter-element whitespace runs was O(N) per
            // text event = O(N²) per document).
            //
            // libxml2 2.9.14: only a plain text node (named "text", or any
            // text node in HTML) coalesces; with the parser's bookkeeping
            // reset (`nodemem` 0: the node was not built by this text run,
            // e.g. a copied entity child) the bytes are appended with
            // xmlTextConcat. The node keeps the line of its creation.
            let last = (*parent).last;
            if !last.is_null()
                && (*last).type_ == XML_TEXT_NODE as c_int
                && ((*ctxt).html != 0 || is_plain_text_name((*last).name))
            {
                if (*ctxt).nodemem != 0 {
                    merge_into_text_node(ctxt, last, ch, len);
                } else {
                    tree::text_concat(last, ch, len);
                    if !(*parent).children.is_null() {
                        let l = libc::strlen((*last).content as *const c_char);
                        (*ctxt).nodelen = c_int::try_from(l).unwrap_or(c_int::MAX);
                        (*ctxt).nodemem = (*ctxt).nodelen.saturating_add(1);
                    }
                }
                return;
            }

            let text = parser_new_text_node(ctxt, ch, len, false);

            if !text.is_null() {
                tree::add_child(parent, text);
                // UPSTREAM-PARITY (SAX2.c xmlSAX2Text): a freshly created node
                // starts its content bookkeeping at exactly (len, len + 1).
                (*ctxt).nodelen = len;
                (*ctxt).nodemem = len + 1;
                set_text_node_line(ctxt, text, XML_TEXT_NODE as c_int);
            }
        }
    }

    /// Whether a text node carries libxml2's plain `xmlStringText` name
    /// ("text"), as opposed to `xmlStringTextNoenc` or the "nbktext" of an
    /// entity's shared text, which never coalesce.
    unsafe fn is_plain_text_name(name: *const xmlChar) -> bool {
        // SAFETY: a node name is NULL or a NUL-terminated string.
        !name.is_null() && unsafe { core::ffi::CStr::from_ptr(name.cast()) }.to_bytes() == b"text"
    }

    /// Whether `prefix` (non-NULL, NUL-terminated) is `xml`.
    unsafe fn is_xml_prefix(prefix: *const xmlChar) -> bool {
        // SAFETY: the caller passes a NUL-terminated string.
        unsafe { core::ffi::CStr::from_ptr(prefix.cast()) }.to_bytes() == b"xml"
    }

    /// libxml2 2.9.14 SAX2.c `xmlNsWarnMsg(ctxt,
    /// XML_NS_ERR_UNDEFINED_NAMESPACE, msg, prefix, NULL)`: a namespace
    /// warning at the parser's position. It sets `errNo` but leaves the
    /// document well-formed, and is dropped once the parser has stopped.
    ///
    /// # Safety
    ///
    /// - `ctxt` must be a valid parser context; `str1` NULL or a C string.
    unsafe fn raise_ns_warning(
        ctxt: *mut _xmlParserCtxt,
        msg: &core::ffi::CStr,
        str1: *const xmlChar,
    ) {
        const XML_NS_ERR_UNDEFINED_NAMESPACE: c_int = 201;
        unsafe {
            if (*ctxt).disableSAX != 0
                && (*ctxt).instate
                    == crate::libxml2::abi::types::xmlParserInputState::XML_PARSER_EOF as c_int
            {
                return;
            }
            let mut file_ptr: *const c_char = ptr::null();
            let mut line: c_int = 0;
            let mut col: c_int = 0;
            let mut window: Option<(Vec<u8>, usize)> = None;
            if !(*ctxt).input.is_null() {
                let inp = &*(*ctxt).input;
                file_ptr = inp.filename as *const c_char;
                line = inp.line;
                col = inp.col;
                if !inp.base.is_null()
                    && !inp.end.is_null()
                    && (inp.end as usize) >= (inp.base as usize)
                {
                    let len = inp.end.offset_from(inp.base) as usize;
                    let data = core::slice::from_raw_parts(inp.base, len);
                    let byte_pos = if inp.cur.is_null() {
                        0
                    } else {
                        inp.cur.offset_from(inp.base) as usize
                    };
                    window = crate::libxml2::xml::parser::tokenizer::window_at_data(data, byte_pos);
                }
            }
            (*ctxt).errNo = XML_NS_ERR_UNDEFINED_NAMESPACE;
            let delivery = crate::libxml2::xml::errors::parser_delivery(ctxt);
            let window_ref = window.as_ref().map(|(w, caret)| (w.as_slice(), *caret));
            crate::libxml2::xml::errors::raise_error_streamed(
                ctxt as *mut c_void,
                crate::libxml2::abi::types::XML_FROM_NAMESPACE,
                XML_NS_ERR_UNDEFINED_NAMESPACE,
                crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_WARNING as c_int,
                file_ptr,
                line,
                col,
                str1.cast(),
                ptr::null(),
                ptr::null(),
                0,
                msg.as_ptr(),
                window_ref,
                None,
                delivery,
                None,
            );
        }
    }

    /// `ignorableWhitespace` handler that behaves like `characters`.
    ///
    /// # UPSTREAM-PARITY (SAX2.c xmlSAXVersion)
    ///
    /// Upstream does not define a separate function for this slot: the default
    /// SAX2 handler stores the SAME pointer as `characters`. This helper is kept
    /// as the explicit, name-bearing equivalent; the handler table
    /// ([`super::xmlSAX2InitDefaultSAXHandler`]) installs `characters` directly
    /// so the identity test in `xmlCharacters` behaves exactly like upstream.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `ch` must be a valid pointer to a buffer of at least `len` bytes.
    pub unsafe extern "C" fn ignorableWhitespace(ctx: *mut c_void, ch: *const xmlChar, len: c_int) {
        // SAFETY: Same safety requirements as `characters`.
        unsafe { characters(ctx, ch, len) };
    }

    // ═══════════════════════════════════════════════════════════════════════
    // Comment and PI handlers
    // ═══════════════════════════════════════════════════════════════════════

    /// Default `comment` handler.
    ///
    /// Creates a comment node and adds it to the current element or document.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `value` must be a valid null-terminated string or NULL.
    pub unsafe extern "C" fn comment(ctx: *mut c_void, value: *const xmlChar) {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() {
            return;
        }

        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &*ctxt;

            let parent = if c.nodeNr > 0 && !c.nodeTab.is_null() {
                let idx = (c.nodeNr - 1) as usize;
                *c.nodeTab.add(idx)
            } else {
                c.myDoc as *mut _xmlNode
            };

            if parent.is_null() {
                return;
            }

            let comment_node = tree::new_comment(value);
            if !comment_node.is_null() {
                (*comment_node).line = current_line(ctxt);
                tree::add_child(parent, comment_node);
            }
        }
    }

    /// Default `processingInstruction` handler.
    ///
    /// Creates a PI node and adds it to the current element or document.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `target` and `data` must be valid null-terminated strings or NULL.
    pub unsafe extern "C" fn processingInstruction(
        ctx: *mut c_void,
        target: *const xmlChar,
        data: *const xmlChar,
    ) {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || target.is_null() {
            return;
        }

        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &*ctxt;

            let parent = if c.nodeNr > 0 && !c.nodeTab.is_null() {
                let idx = (c.nodeNr - 1) as usize;
                *c.nodeTab.add(idx)
            } else {
                c.myDoc as *mut _xmlNode
            };

            if parent.is_null() {
                return;
            }

            let pi_node = tree::new_pi(target, data);
            if !pi_node.is_null() {
                (*pi_node).line = current_line(ctxt);
                tree::add_child(parent, pi_node);
            }
        }
    }

    // ═══════════════════════════════════════════════════════════════════════
    // CDATA handler
    // ═══════════════════════════════════════════════════════════════════════

    /// Default `cdataBlock` handler.
    ///
    /// Creates a CDATA section node and adds it to the current element.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `value` must be a valid pointer to a buffer of at least `len` bytes.
    pub unsafe extern "C" fn cdataBlock(ctx: *mut c_void, value: *const xmlChar, len: c_int) {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || value.is_null() || len <= 0 {
            return;
        }

        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &*ctxt;

            let parent = if c.nodeNr > 0 && !c.nodeTab.is_null() {
                let idx = (c.nodeNr - 1) as usize;
                *c.nodeTab.add(idx)
            } else {
                c.myDoc as *mut _xmlNode
            };

            if parent.is_null() {
                return;
            }

            // UPSTREAM-PARITY (SAX2.c xmlSAX2Text via xmlSAX2CDataBlock,
            // libxml2 2.9.14): a CDATA section right after another merges into
            // it, as same-type text does (`<![CDATA[a]]><![CDATA[b]]>` is one
            // "ab" node in C PHP).
            let last = (*parent).last;
            if !last.is_null() && (*last).type_ == XML_CDATA_SECTION_NODE as c_int {
                if (*ctxt).nodemem != 0 {
                    merge_into_text_node(ctxt, last, value, len);
                } else {
                    tree::text_concat(last, value, len);
                    let l = libc::strlen((*last).content as *const c_char);
                    (*ctxt).nodelen = c_int::try_from(l).unwrap_or(c_int::MAX);
                    (*ctxt).nodemem = (*ctxt).nodelen.saturating_add(1);
                }
                return;
            }
            let cdata = tree::new_cdata_block(c.myDoc, value, len);
            if !cdata.is_null() {
                (*cdata).line = current_line(ctxt);
                tree::add_child(parent, cdata);
                // The create branch resets the content bookkeeping, so a
                // later merge starts from a consistent (len, len + 1).
                (*ctxt).nodelen = len;
                (*ctxt).nodemem = len + 1;
            }
        }
    }

    // ═══════════════════════════════════════════════════════════════════════
    // DTD / Subset handlers
    // ═══════════════════════════════════════════════════════════════════════

    /// Default `internalSubset` handler.
    ///
    /// Creates a DTD node for the internal subset.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `name`, `ext_id`, `sys_id` must be valid null-terminated strings or NULL.
    pub unsafe extern "C" fn internalSubset(
        ctx: *mut c_void,
        name: *const xmlChar,
        ext_id: *const xmlChar,
        sys_id: *const xmlChar,
    ) {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || name.is_null() {
            return;
        }

        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &mut *ctxt;

            if c.myDoc.is_null() {
                return;
            }

            // UPSTREAM-PARITY (SAX2.c xmlSAX2InternalSubset): a pre-existing
            // internal subset is unlinked and freed before the new one is
            // created with xmlCreateIntSubset (which links the DTD node into
            // the document's child list before the first element node).
            let old = (*(c.myDoc)).intSubset;
            if !old.is_null() {
                tree::unlink_node(old as *mut crate::libxml2::abi::structs::_xmlNode);
                crate::libxml2::xml::dtd::free_dtd(old);
                (*(c.myDoc)).intSubset = ptr::null_mut();
            }
            crate::libxml2::xml::dtd::create_int_subset(c.myDoc, name, ext_id, sys_id);
        }
    }

    /// Default `externalSubset` handler.
    ///
    /// Records the external subset reference.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `name`, `ext_id`, `sys_id` must be valid null-terminated strings or NULL.
    pub unsafe extern "C" fn externalSubset(
        ctx: *mut c_void,
        name: *const xmlChar,
        ext_id: *const xmlChar,
        sys_id: *const xmlChar,
    ) {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || name.is_null() {
            return;
        }

        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &mut *ctxt;

            if c.myDoc.is_null() {
                return;
            }

            // UPSTREAM-PARITY (SAX2.c xmlSAX2ExternalSubset, libxml2
            // 2.9.14): the handler only loads the external subset (when
            // validating or XML_PARSE_DTDLOAD is set), which the parser
            // here does itself (`XmlParser::parse_external_subset`, through
            // xmlNewDtd). It never makes the internal subset the external
            // one: `doc->extSubset` stays NULL until the external subset is
            // loaded, so xmlValidateDocument still loads it later.
            let _ = (name, ext_id, sys_id);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════
    // Entity handlers
    // ═══════════════════════════════════════════════════════════════════════

    /// Default `entityDecl` handler.
    ///
    /// Creates an entity node and adds it to the document's entity table.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - All pointer arguments must be valid null-terminated strings or NULL.
    pub unsafe extern "C" fn entityDecl(
        ctx: *mut c_void,
        name: *const xmlChar,
        type_: c_int,
        pub_id: *const xmlChar,
        sys_id: *const xmlChar,
        content: *mut xmlChar,
    ) {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || name.is_null() {
            return;
        }

        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &*ctxt;
            if c.myDoc.is_null() {
                return;
            }

            let _entity = tree::new_entity(
                c.myDoc,
                name,
                type_,
                pub_id,
                sys_id,
                content as *const xmlChar,
            );
            // The entity is added to the document's entities hash by new_entity.
            // Nothing further to do here.
        }
    }

    /// Default `attributeDecl` handler.
    ///
    /// Records an attribute declaration for the given element.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - All pointer arguments must be valid null-terminated strings or NULL.
    pub const unsafe extern "C" fn attributeDecl(
        _ctx: *mut c_void,
        _elem: *const xmlChar,
        _fullname: *const xmlChar,
        _type_: c_int,
        _def: c_int,
        _default_value: *const xmlChar,
        _tree: *mut _xmlEnumeration,
    ) {
        // In the default handler, attribute declarations are recorded for DTD
        // validation purposes. For now, this is a no-op — the DTD validation
        // infrastructure is not yet implemented.
        //
        // # UPSTREAM-PARITY
        //
        // Upstream libxml2's xmlSAX2AttributeDecl creates an xmlAttribute node
        // and adds it to the DTD's attribute declaration table. This will be
        // implemented when DTD validation is added.
    }

    /// Default `elementDecl` handler.
    ///
    /// Records an element declaration for the given element.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `name` must be a valid null-terminated string.
    /// - `content` must be a valid pointer or NULL.
    pub const unsafe extern "C" fn elementDecl(
        _ctx: *mut c_void,
        _name: *const xmlChar,
        _type_: c_int,
        _content: *mut _xmlElementContent,
    ) {
        // No-op in the default handler — element declaration recording will be
        // implemented alongside DTD validation.
    }

    /// Default `notationDecl` handler.
    ///
    /// Records a notation declaration.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - All pointer arguments must be valid null-terminated strings or NULL.
    pub const unsafe extern "C" fn notationDecl(
        _ctx: *mut c_void,
        _name: *const xmlChar,
        _pub_id: *const xmlChar,
        _sys_id: *const xmlChar,
    ) {
        // No-op in the default handler — notation declarations will be
        // implemented when DTD support is fully operational.
    }

    /// Default `unparsedEntityDecl` handler.
    ///
    /// Records an unparsed entity declaration.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - All pointer arguments must be valid null-terminated strings or NULL.
    pub const unsafe extern "C" fn unparsedEntityDecl(
        _ctx: *mut c_void,
        _name: *const xmlChar,
        _pub_id: *const xmlChar,
        _sys_id: *const xmlChar,
        _notation: *const xmlChar,
    ) {
        // No-op in the default handler — unparsed entity declarations will be
        // implemented when DTD support is fully operational.
    }

    // ═══════════════════════════════════════════════════════════════════════
    // Entity resolution
    // ═══════════════════════════════════════════════════════════════════════

    /// Default `resolveEntity` handler.
    ///
    /// Returns NULL — no external entity resolution by default.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `pub_id` and `sys_id` must be valid null-terminated strings or NULL.
    pub const unsafe extern "C" fn resolveEntity(
        _ctx: *mut c_void,
        _pub_id: *const xmlChar,
        _sys_id: *const xmlChar,
    ) -> *mut _xmlParserInput {
        // Default handler does not resolve entities — return NULL.
        ptr::null_mut()
    }

    // ═══════════════════════════════════════════════════════════════════════
    // Stub handlers (minimal implementations)
    // ═══════════════════════════════════════════════════════════════════════

    /// Default `isStandalone` handler.
    ///
    /// Returns -1 (standalone status unknown/not declared).
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    pub const unsafe extern "C" fn isStandalone(_ctx: *mut c_void) -> c_int {
        -1
    }

    /// Default `hasInternalSubset` handler.
    ///
    /// Returns 1 if the document has an internal subset, 0 otherwise.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    pub unsafe extern "C" fn hasInternalSubset(ctx: *mut c_void) -> c_int {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() {
            return 0;
        }
        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &*ctxt;
            if c.myDoc.is_null() {
                return 0;
            }
            if (*(c.myDoc)).intSubset.is_null() {
                0
            } else {
                1
            }
        }
    }

    /// Default `hasExternalSubset` handler.
    ///
    /// Returns 1 if the document has an external subset, 0 otherwise.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    pub unsafe extern "C" fn hasExternalSubset(ctx: *mut c_void) -> c_int {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() {
            return 0;
        }
        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &*ctxt;
            if c.myDoc.is_null() {
                return 0;
            }
            if (*(c.myDoc)).extSubset.is_null() {
                0
            } else {
                1
            }
        }
    }

    /// Default `getEntity` handler.
    ///
    /// Looks up an entity in the document's entity table.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `name` must be a valid null-terminated string.
    pub unsafe extern "C" fn getEntity(ctx: *mut c_void, name: *const xmlChar) -> *mut _xmlEntity {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || name.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &*ctxt;
            if c.myDoc.is_null() {
                return ptr::null_mut();
            }
            tree::get_doc_entity(c.myDoc, name)
        }
    }

    /// Default `getParameterEntity` handler.
    ///
    /// Looks up a parameter entity in the document's entity table.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `name` must be a valid null-terminated string.
    pub unsafe extern "C" fn getParameterEntity(
        ctx: *mut c_void,
        name: *const xmlChar,
    ) -> *mut _xmlEntity {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || name.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &*ctxt;
            if c.myDoc.is_null() {
                return ptr::null_mut();
            }
            tree::get_parameter_entity(c.myDoc, name)
        }
    }

    /// Default `setDocumentLocator` handler.
    ///
    /// No-op — the default handler does not use the locator.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `loc` must be a valid pointer to an `_xmlSAXLocator`.
    pub const unsafe extern "C" fn setDocumentLocator(
        _ctx: *mut c_void,
        _loc: *mut _xmlSAXLocator,
    ) {
        // No-op in the default handler.
    }

    /// Default `reference` handler.
    ///
    /// No-op — entity references are expanded by the parser before reaching
    /// the default handler.
    ///
    /// # SAFETY
    ///
    /// Default `reference` handler.
    ///
    /// Creates an ENTITY_REF node in the tree (upstream default behavior when
    /// entity substitution is off).
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `name` must be a valid null-terminated string.
    ///
    /// SAX locator callback: public ID (upstream SAX2.c
    ///
    /// `xmlSAX2GetPublicId` returns NULL).
    pub const unsafe extern "C" fn getPublicId(_ctx: *mut c_void) -> *const xmlChar {
        ptr::null()
    }

    /// SAX locator callback: system ID (upstream SAX2.c
    /// `xmlSAX2GetSystemId` returns the input filename).
    pub unsafe extern "C" fn getSystemId(ctx: *mut c_void) -> *const xmlChar {
        if ctx.is_null() {
            return ptr::null();
        }
        // SAFETY: ctx is a valid parser context.
        let ctxt = ctx as *mut crate::libxml2::abi::structs::_xmlParserCtxt;
        unsafe {
            if (*ctxt).input.is_null() {
                return ptr::null();
            }
            let filename = (*(*ctxt).input).filename;
            if filename.is_null() {
                ptr::null()
            } else {
                filename as *const xmlChar
            }
        }
    }

    /// SAX locator callback: current line (upstream SAX2.c
    /// `xmlSAX2GetLineNumber` returns the input stream's line).
    pub unsafe extern "C" fn getLineNumber(ctx: *mut c_void) -> c_int {
        if ctx.is_null() {
            return 0;
        }
        // SAFETY: ctx is a valid parser context.
        let ctxt = ctx as *mut crate::libxml2::abi::structs::_xmlParserCtxt;
        unsafe {
            if (*ctxt).input.is_null() {
                0
            } else {
                (*(*ctxt).input).line
            }
        }
    }

    /// SAX locator callback: current column (upstream SAX2.c
    /// `xmlSAX2GetColumnNumber` returns the input stream's column).
    pub unsafe extern "C" fn getColumnNumber(ctx: *mut c_void) -> c_int {
        if ctx.is_null() {
            return 0;
        }
        // SAFETY: ctx is a valid parser context.
        let ctxt = ctx as *mut crate::libxml2::abi::structs::_xmlParserCtxt;
        unsafe {
            if (*ctxt).input.is_null() {
                0
            } else {
                (*(*ctxt).input).col
            }
        }
    }

    /// Handle an entity reference by creating an `XML_ENTITY_REF_NODE`.
    ///
    /// # Safety
    ///
    /// - `ctx` must be NULL or a valid pointer to an `_xmlParserCtxt` that
    ///   stays alive for the call; `name` must be NULL or a valid
    ///   NUL-terminated string; the context's `nodeTab`, `myDoc` and entity
    ///   table must be consistent while the reference node is created and
    ///   linked into the tree.
    pub unsafe extern "C" fn reference(ctx: *mut c_void, name: *const xmlChar) {
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || name.is_null() {
            return;
        }

        // SAFETY: The context is guaranteed valid by the caller.
        unsafe {
            let c = &*ctxt;

            let parent = if c.nodeNr > 0 && !c.nodeTab.is_null() {
                let idx = (c.nodeNr - 1) as usize;
                *c.nodeTab.add(idx)
            } else {
                c.myDoc as *mut _xmlNode
            };

            if parent.is_null() {
                return;
            }

            // UPSTREAM-PARITY (tree.c xmlNewReference): the reference node
            // carries the entity's content (shared pointer) and points its
            // child list at the entity declaration node itself.
            let ent = crate::libxml2::xml::entities::get_entity(c.myDoc, name);

            let ref_node = allocator::xmlMallocZero(size_of::<_xmlNode>()) as *mut _xmlNode;
            if !ref_node.is_null() {
                (*ref_node).type_ = XML_ENTITY_REF_NODE as c_int;
                (*ref_node).name = crate::libxml2::xml::string::xml_strdup(name);
                (*ref_node).doc = c.myDoc;
                (*ref_node).line = current_line(ctxt);
                if !ent.is_null() {
                    (*ref_node).content = (*ent).content;
                    (*ref_node).children = ent as *mut _xmlNode;
                    (*ref_node).last = ent as *mut _xmlNode;
                }
                tree::add_child(parent, ref_node);
            }
        }
    }

    // ═══════════════════════════════════════════════════════════════════════
    // Error handlers
    // ═══════════════════════════════════════════════════════════════════════

    /// Default `warning` handler.
    ///
    /// Logs a warning message via the error reporting infrastructure.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `msg` must be a valid null-terminated C string.
    #[allow(dead_code)]
    pub unsafe extern "C" fn warning(ctx: *mut c_void, msg: *const c_char) {
        // SAFETY: The context is guaranteed valid by the caller.
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || msg.is_null() {
            return;
        }

        // SAFETY: The message string is guaranteed valid by the caller.
        unsafe {
            let c = &mut *ctxt;
            c.nbWarnings += 1;
            // In Phase 3, this will route through the structured error system.
            // For now, the parser context tracks the error count.
        }
    }

    /// Default `error` handler.
    ///
    /// Logs an error message via the error reporting infrastructure.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `msg` must be a valid null-terminated C string.
    pub unsafe extern "C" fn error(ctx: *mut c_void, msg: *const c_char) {
        // SAFETY: The context is guaranteed valid by the caller.
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || msg.is_null() {
            return;
        }

        // SAFETY: The message string is guaranteed valid by the caller.
        unsafe {
            let c = &mut *ctxt;
            c.nbErrors += 1;
            c.wellFormed = 0;
            // In Phase 3, this will route through the structured error system.
        }
    }

    /// Default `fatalError` handler.
    ///
    /// Logs a fatal error message and marks the document as not well-formed.
    ///
    /// # SAFETY
    ///
    /// - `ctx` must be a valid pointer to an `_xmlParserCtxt`.
    /// - `msg` must be a valid null-terminated C string.
    #[allow(dead_code)]
    pub unsafe extern "C" fn fatalError(ctx: *mut c_void, msg: *const c_char) {
        // SAFETY: The context is guaranteed valid by the caller.
        let ctxt = unsafe { ctxt_from_ctx(ctx) };
        if ctxt.is_null() || msg.is_null() {
            return;
        }

        // SAFETY: The message string is guaranteed valid by the caller.
        unsafe {
            let c = &mut *ctxt;
            c.nbErrors += 1;
            c.wellFormed = 0;
            // In Phase 3, this will route through the structured error system.
        }
    }
}
